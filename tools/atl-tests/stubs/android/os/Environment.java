package android.os;

import java.io.File;

public class Environment {
	/** The tests point this at a throwaway directory; Roblox gets the app data dir. */
	public static File getExternalStorageDirectory() {
		return new File(System.getProperty("atl.test.datadir", "/tmp"));
	}
}
