package android.os;

public class Handler {
	public Handler(Looper looper) {}
	// Runs the callback inline so the tests can assert on it.
	public boolean post(Runnable r) { r.run(); return true; }
}
