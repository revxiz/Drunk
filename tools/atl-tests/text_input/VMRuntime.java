package dalvik.system;

import java.lang.reflect.Array;

/* Minimal host-JVM stub so ATL's SpannableStringBuilder / ArrayUtils can run in unit tests. */
public final class VMRuntime {
	private static final VMRuntime INSTANCE = new VMRuntime();

	public static VMRuntime getRuntime() {
		return INSTANCE;
	}

	public Object newUnpaddedArray(Class<?> componentType, int minLength) {
		return Array.newInstance(componentType, minLength);
	}
}
