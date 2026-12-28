// Host-side regression tests for Drunk's ATL cookie patch. Compiles the real
// src/api-impl/android/webkit/CookieManager.java against a handful of stubs and
// drives it the way Roblox does, because a session cookie that is not restored
// costs the user a login every run.
//
// Run: tools/atl-tests/run.sh
package test;

import android.webkit.CookieManager;
import java.io.File;
import java.lang.reflect.Field;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;

public class CookieManagerTest {
	static int failures;

	static void check(boolean ok, String what) {
		System.out.println((ok ? "ok: " : "FAIL: ") + what);
		if (!ok) failures++;
	}

	/** CookieManager caches its singleton; drop it so load()/save() run again. */
	static CookieManager restart() throws Exception {
		Field instance = CookieManager.class.getDeclaredField("instance");
		instance.setAccessible(true);
		instance.set(null, null);
		return CookieManager.getInstance();
	}

	static List<String> values_of(String header, String name) {
		List<String> out = new ArrayList<>();
		if (header == null) return out;
		for (String pair : header.split("; "))
			if (pair.startsWith(name + "=")) out.add(pair.substring(name.length() + 1));
		return out;
	}

	public static void main(String[] args) throws Exception {
		File data = Files.createTempDirectory("atl-cookie-test").toFile();
		System.setProperty("atl.test.datadir", data.getPath());
		CookieManager cm = restart();

		// Roblox issues the token against www.roblox.com, then re-issues it on use.
		cm.setCookie("https://www.roblox.com/",
			".ROBLOSECURITY=ONE; path=/; domain=.roblox.com; httpOnly; secure");
		check(values_of(cm.getCookie("https://accountsettings.roblox.com/v1/email"), ".ROBLOSECURITY")
				.equals(List.of("ONE")), "issued token is served to another roblox.com subdomain");

		cm.setCookie("roblox.com", ".ROBLOSECURITY=TWO; path=/; domain=.roblox.com; httpOnly; secure");
		check(values_of(cm.getCookie("https://accountsettings.roblox.com/v1/email"), ".ROBLOSECURITY")
				.equals(List.of("TWO")), "rotation replaces the token instead of joining it");

		// A bare host is one site with ".roblox.com": java.net would otherwise keep
		// both buckets and send the name twice, and Roblox authenticates the dead one.
		cm.setCookie("https://roblox.com/", ".ROBLOSECURITY=THREE; path=/; httpOnly; secure");
		List<String> all = values_of(cm.getCookie("https://www.roblox.com/"), ".ROBLOSECURITY");
		check(all.equals(List.of("THREE")), "host-only and domain cookies collapse to the newest: " + all);

		// The whole point: it must still be there after the app is killed and started.
		check(restart().getCookie("https://www.roblox.com/") != null, "cookie survives a restart");
		all = values_of(restart().getCookie("https://users.roblox.com/v1/users/authenticated"), ".ROBLOSECURITY");
		check(all.equals(List.of("THREE")), "restart serves one token, the live one: " + all);

		check(values_of(cm.getCookie("http://www.roblox.com/"), ".ROBLOSECURITY").isEmpty(),
			"Secure token is withheld over plain http");
		check(values_of(cm.getCookie("roblox.com"), ".ROBLOSECURITY").equals(List.of("THREE")),
			"a bare host read is https, so the Secure token is served");

		// Cookies for a different site are untouched by the dedupe.
		cm.setCookie("https://api.roblox.com/", "sid=S1; path=/");
		cm.setCookie("https://api.roblox.com/", "sid=S2; path=/v1");
		String both = cm.getCookie("https://api.roblox.com/v1/x");
		check(both != null && both.contains("sid=S1") && both.contains("sid=S2"),
			"same name at different paths is kept as two cookies");
		check(!cm.getCookie("https://api.roblox.com/other").contains("sid=S2"),
			"a /v1 cookie is not sent for a path outside /v1");

		cm.removeAllCookies(null);
		check(cm.getCookie("https://www.roblox.com/") == null, "removeAllCookies clears the jar");
		check(restart().getCookie("https://www.roblox.com/") == null, "the cleared jar stays cleared after restart");

		// The jar is supposed to hold session cookies too, like Android's.
		cm.setCookie("https://www.roblox.com/", ".ROBLOSECURITY=SESSIONED; path=/; domain=.roblox.com; httpOnly; secure");
		CookieManager restart = restart();
		check(values_of(restart.getCookie("https://www.roblox.com/"), ".ROBLOSECURITY")
				.equals(List.of("SESSIONED")), "a Secure session cookie survives a restart with its value");
		restart.removeSessionCookies(null);
		check(values_of(restart.getCookie("https://www.roblox.com/"), ".ROBLOSECURITY").isEmpty(),
			"removeSessionCookies clears the Secure session cookie");
		check(values_of(restart().getCookie("https://www.roblox.com/"), ".ROBLOSECURITY").isEmpty(),
			"the cleared session cookie stays cleared after restart");

		System.out.println(failures == 0 ? "\nATL COOKIE TESTS PASSED" : "\nATL COOKIE TESTS FAILED");
		System.exit(failures == 0 ? 0 : 1);
	}
}
