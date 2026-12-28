package android.util;

public class Slog {
	public static void w(String tag, String msg) { System.out.println("W/" + tag + ": " + msg); }
	public static void w(String tag, String msg, Throwable e) { System.out.println("W/" + tag + ": " + msg + " " + e); }
	public static void e(String tag, String msg) { System.out.println("E/" + tag + ": " + msg); }
	public static void e(String tag, String msg, Throwable e) { System.out.println("E/" + tag + ": " + msg + " " + e); }
	public static void i(String tag, String msg) { System.out.println("I/" + tag + ": " + msg); }
}
