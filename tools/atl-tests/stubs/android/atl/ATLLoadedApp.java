package android.atl;

import android.app.Application;

public class ATLLoadedApp {
	private static final Application primary = new Application();

	static {
		primary.pkg.packageName = System.getProperty("atl.test.package", "com.roblox.client");
	}

	public static Application getPrimaryApplication() { return primary; }
}
