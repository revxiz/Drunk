package android.app;

import android.content.pm.PackageInfo;

public class Application {
	public PackageInfo pkg = new PackageInfo();

	// ATL's real Application is a class loader over the APK's dex files; the tests
	// only need CookieManager's NewPipe probe to say "not found".
	public Class<?> loadClass(String name) throws ClassNotFoundException {
		throw new ClassNotFoundException(name);
	}
}
