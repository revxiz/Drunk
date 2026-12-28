//! dex-audit: which platform classes, methods and fields does an app's code use that a runtime lacks?
//!
//!   dex-audit --framework core-oj.dex api-impl.dex ... --app classes.dex classes2.dex ...
//!
//! Every reference in the app's code is resolved the way ART resolves it (the class, its superclasses,
//! then all their interfaces). A reference that ends in a platform class without a match would throw
//! NoSuchMethodError, NoSuchFieldError or NoClassDefFoundError when that code runs.

mod dex;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::process::ExitCode;

use dex::{CodeRef, Dex, NO_INDEX};

const PLATFORM_PREFIXES: &[&str] = &[
    "Landroid/", "Ljava/", "Ljavax/", "Ldalvik/", "Llibcore/", "Lorg/json/", "Lorg/xml/", "Lorg/w3c/",
    "Lorg/apache/http/", "Lcom/android/", "Lsun/",
];

#[derive(Default)]
struct ClassInfo {
    superclass: Option<String>,
    interfaces: Vec<String>,
    methods: HashSet<(String, String)>,
    fields: HashSet<(String, String)>,
    platform: bool,
}

#[derive(Default)]
struct Model {
    classes: HashMap<String, ClassInfo>,
}

enum Lookup {
    Found,
    /// Not found; the first platform class the search passed through owns the gap.
    Missing { owner: String },
    /// The class itself, or one of its ancestors, doesn't exist.
    NoClass(String),
    /// Missing, but only app classes (and Object) were searched: not the platform's business.
    AppOnly,
}

impl Model {
    fn add(&mut self, dex: &Dex, platform: bool) {
        for def in &dex.classes {
            let name = dex.type_name(def.class).to_owned();
            // the boot class path is searched first, so the first definition of a name wins
            if self.classes.contains_key(&name) {
                continue;
            }
            let mut info = ClassInfo { platform, ..Default::default() };
            if def.superclass != NO_INDEX {
                info.superclass = Some(dex.type_name(def.superclass).to_owned());
            }
            info.interfaces = def.interfaces.iter().map(|&t| dex.type_name(t).to_owned()).collect();
            for m in &def.methods {
                let (_, mname, sig) = dex.method(m.method);
                info.methods.insert((mname.to_owned(), sig));
            }
            for &f in &def.fields {
                let (_, fname, ty) = dex.field(f);
                info.fields.insert((fname.to_owned(), ty.to_owned()));
            }
            self.classes.insert(name, info);
        }
    }

    /// The class and its superclasses in order, or the first name in that chain that isn't defined.
    fn chain<'a>(&'a self, class: &'a str) -> Result<Vec<(&'a str, &'a ClassInfo)>, String> {
        let mut out = Vec::new();
        let mut cur = Some(class);
        while let Some(name) = cur {
            let info = self.classes.get(name).ok_or_else(|| name.to_owned())?;
            out.push((name, info));
            cur = info.superclass.as_deref();
        }
        Ok(out)
    }

    fn lookup(&self, class: &str, member: &(String, String), field: bool) -> Lookup {
        if class.starts_with('[') {
            return Lookup::Found; // arrays only have Object's members, plus clone()
        }
        let chain = match self.chain(class) {
            Ok(chain) => chain,
            Err(missing) => return Lookup::NoClass(missing),
        };
        let has = |info: &ClassInfo| if field { info.fields.contains(member) } else { info.methods.contains(member) };
        if chain.iter().any(|(_, info)| has(info)) {
            return Lookup::Found;
        }
        if !field
            && matches!(class, "Ljava/lang/invoke/MethodHandle;" | "Ljava/lang/invoke/VarHandle;")
            && chain[0].1.methods.iter().any(|(name, _)| *name == member.0)
        {
            return Lookup::Found; // signature-polymorphic: any proto matches the native varargs declaration
        }
        let mut queue: VecDeque<&str> = chain.iter().flat_map(|(_, i)| i.interfaces.iter().map(String::as_str)).collect();
        let mut seen = HashSet::new();
        while let Some(name) = queue.pop_front() {
            if !seen.insert(name) {
                continue;
            }
            let Some(info) = self.classes.get(name) else { return Lookup::NoClass(name.to_owned()) };
            if has(info) {
                return Lookup::Found;
            }
            queue.extend(info.interfaces.iter().map(String::as_str));
        }
        if !field && let Some(object) = self.classes.get("Ljava/lang/Object;") && object.methods.contains(member) {
            return Lookup::Found; // interfaces inherit Object's public methods
        }
        match chain.iter().find(|(name, info)| info.platform && *name != "Ljava/lang/Object;") {
            Some((name, _)) => Lookup::Missing { owner: (*name).to_owned() },
            None => Lookup::AppOnly,
        }
    }
}

fn is_platform_name(name: &str) -> bool {
    let element = name.trim_start_matches('[');
    PLATFORM_PREFIXES.iter().any(|p| element.starts_with(p))
}

fn load(paths: &[String]) -> Result<Vec<Dex>, String> {
    paths
        .iter()
        .map(|p| {
            let data = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
            Dex::parse(data).map_err(|e| format!("{p}: {e}"))
        })
        .collect()
}

#[derive(Default)]
struct Report {
    /// owner class -> member description -> callers
    members: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// missing class -> callers
    classes: BTreeMap<String, BTreeSet<String>>,
}

fn run(framework: &[String], app: &[String]) -> Result<Report, String> {
    let framework = load(framework)?;
    let app = load(app)?;
    let mut model = Model::default();
    for d in &framework {
        model.add(d, true);
    }
    for d in &app {
        model.add(d, false);
    }

    let mut report = Report::default();
    let mut refs = Vec::new();
    for d in &app {
        for def in &d.classes {
            let caller = d.type_name(def.class);
            refs.clear();
            for m in def.methods.iter().filter(|m| m.code_off != 0) {
                d.code_refs(m.code_off, &mut refs).map_err(|e| format!("{caller}: {e}"))?;
            }
            refs.sort_unstable();
            refs.dedup();
            for &r in &refs {
                let (class, description, lookup) = match r {
                    CodeRef::Method(i) => {
                        let (class, name, sig) = d.method(i);
                        let member = (name.to_owned(), sig);
                        let lookup = model.lookup(class, &member, false);
                        (class, format!("M {}{}", member.0, member.1), lookup)
                    }
                    CodeRef::Field(i) => {
                        let (class, name, ty) = d.field(i);
                        let member = (name.to_owned(), ty.to_owned());
                        let lookup = model.lookup(class, &member, true);
                        (class, format!("F {}:{}", member.0, member.1), lookup)
                    }
                    CodeRef::Type(i) => {
                        let ty = d.type_name(i);
                        let element = ty.trim_start_matches('[');
                        let missing = element.starts_with('L') && !model.classes.contains_key(element);
                        let lookup = if missing { Lookup::NoClass(element.to_owned()) } else { Lookup::Found };
                        (ty, String::new(), lookup)
                    }
                };
                match lookup {
                    Lookup::Found | Lookup::AppOnly => {}
                    Lookup::NoClass(missing) => {
                        if is_platform_name(&missing) {
                            report.classes.entry(missing).or_default().insert(caller.to_owned());
                        }
                    }
                    Lookup::Missing { owner } => {
                        let description = if owner == class { description } else { format!("{description} (via {class})") };
                        report.members.entry(owner).or_default().entry(description).or_default().insert(caller.to_owned());
                    }
                }
            }
        }
    }
    Ok(report)
}

fn print_callers(callers: &BTreeSet<String>) -> String {
    let mut shown: Vec<&str> = callers.iter().map(String::as_str).take(3).collect();
    if callers.len() > 3 {
        shown.push("...");
    }
    format!("{} caller(s): {}", callers.len(), shown.join(", "))
}

fn main() -> ExitCode {
    let mut framework = Vec::new();
    let mut app = Vec::new();
    let mut target: Option<&mut Vec<String>> = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--framework" => target = Some(&mut framework),
            "--app" => target = Some(&mut app),
            _ => match target.as_deref_mut() {
                Some(list) => list.push(arg),
                None => {
                    eprintln!("usage: dex-audit --framework DEX... --app DEX...");
                    return ExitCode::from(2);
                }
            },
        }
    }
    if framework.is_empty() || app.is_empty() {
        eprintln!("usage: dex-audit --framework DEX... --app DEX...");
        return ExitCode::from(2);
    }
    let report = match run(&framework, &app) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("dex-audit: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("# Missing platform classes ({})", report.classes.len());
    for (class, callers) in &report.classes {
        println!("{class}  {}", print_callers(callers));
    }
    let count: usize = report.members.values().map(BTreeMap::len).sum();
    println!("\n# Missing members ({count}) by owning platform class");
    for (owner, members) in &report.members {
        println!("{owner}");
        for (member, callers) in members {
            println!("  {member}  {}", print_callers(callers));
        }
    }
    ExitCode::SUCCESS
}
