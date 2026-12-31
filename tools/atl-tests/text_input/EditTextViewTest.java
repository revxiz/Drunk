package android.widget;

import android.text.Editable;
import android.text.InputFilter;
import android.text.Spanned;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import java.lang.reflect.Field;
import sun.misc.Unsafe;

/* Regression tests for ATL's View layout-param propagation, TextView/EditText state, and LengthFilter. */
public class EditTextViewTest {
	static class TestParent extends ViewGroup {
		int requestLayoutCalls;

		TestParent() {
			super(null);
		}

		@Override
		public void requestLayout() {
			requestLayoutCalls++;
			super.requestLayout();
		}
	}

	static class AppCompatStyleEditText extends EditText {
		AppCompatStyleEditText() {
			super(null);
		}

		@Override
		public Editable getText() {
			return super.getEditableText();
		}
	}

	static class SimpleSpanned implements Spanned {
		private final String s;

		SimpleSpanned(String s) {
			this.s = s;
		}

		@Override public int length() { return s.length(); }
		@Override public char charAt(int i) { return s.charAt(i); }
		@Override public CharSequence subSequence(int start, int end) { return s.subSequence(start, end); }
		@Override public String toString() { return s; }
		@Override public <T> T[] getSpans(int start, int end, Class<T> type) { return null; }
		@Override public int getSpanStart(Object tag) { return -1; }
		@Override public int getSpanEnd(Object tag) { return -1; }
		@Override public int getSpanFlags(Object tag) { return 0; }
		@Override public int nextSpanTransition(int start, int limit, Class type) { return limit; }
	}

	private static Unsafe unsafe() throws Exception {
		Field f = Unsafe.class.getDeclaredField("theUnsafe");
		f.setAccessible(true);
		return (Unsafe) f.get(null);
	}

	private static <T> T alloc(Class<T> cls) throws Exception {
		return cls.cast(unsafe().allocateInstance(cls));
	}

	private static void check(boolean cond, String msg) {
		if (!cond)
			throw new AssertionError("FAIL: " + msg);
	}

	private static void testViewLayoutParamsAndRequestLayout() throws Exception {
		TestParent parent = alloc(TestParent.class);
		EditText child = alloc(EditText.class);

		Field parentField = View.class.getDeclaredField("parent");
		parentField.setAccessible(true);
		parentField.set(child, parent);

		Field layoutRequestedField = View.class.getDeclaredField("layoutRequested");
		layoutRequestedField.setAccessible(true);

		/* Mirrors Roblox's GONE RbxKeyboard whose layoutRequested is true while its parent is already laid out. */
		layoutRequestedField.setBoolean(child, true);
		layoutRequestedField.setBoolean(parent, false);
		parent.requestLayoutCalls = 0;

		ViewGroup.LayoutParams lp = new ViewGroup.LayoutParams(420, 48);
		child.setLayoutParams(lp);

		check(child.getLayoutParams() == lp, "setLayoutParams stores layout_params before native hook");
		check(parent.requestLayoutCalls == 1, "setLayoutParams propagates requestLayout to parent even when child layoutRequested was already true");
		check(parent.isLayoutRequested(), "parent layoutRequested becomes true");
		check(!child.hasFocus(), "unfocused View.hasFocus() returns false");
		check(!child.isFocused(), "unfocused View.isFocused() returns false");
	}

	private static void testTextViewAndEditTextState() throws Exception {
		EditText et = alloc(EditText.class);
		et.setInputType(0x00020001);
		check(et.getInputType() == 0x00020001, "EditText preserves inputType");

		et.setRawInputType(0x00000081);
		check(et.getInputType() == 0x00000081, "setRawInputType updates inputType");

		et.setImeOptions(0x10000004);
		check(et.getImeOptions() == 0x10000004, "EditText preserves imeOptions");

		et.setTextSize(TypedValue.COMPLEX_UNIT_PX, 22.5f);
		check(Math.abs(et.getTextSize() - 22.5f) < 0.001f, "setTextSize(PX) updates textSizePx");

		et.setGravity(Gravity.RIGHT);
		check(et.getGravity() == Gravity.RIGHT, "setGravity updates gravity");

		InputFilter.LengthFilter lf = new InputFilter.LengthFilter(64000);
		et.setFilters(new InputFilter[] {lf});
		check(et.getFilters().length == 1 && et.getFilters()[0] == lf, "setFilters stores filter array");
		et.setFilters(null);
		check(et.getFilters() != null && et.getFilters().length == 0, "setFilters(null) stores empty array");

		et.setText("abc", TextView.BufferType.EDITABLE);
		check(et.getText().length() == 0, "EditText.getText() safe with widget == 0");
		check(et.getEditableText().length() == 0, "EditText.getEditableText() safe with widget == 0");
		check(et.getSelectionStart() == 0 && et.getSelectionEnd() == 0 && !et.hasSelection(), "selection getters safe with widget == 0");

		/* AppCompatEditText overrides getText() to call super.getEditableText(); must not recurse. */
		AppCompatStyleEditText compat = alloc(AppCompatStyleEditText.class);
		check(compat.getText().length() == 0, "AppCompatEditText-style getText()->getEditableText() does not recurse");
	}

	private static void testLengthFilter() {
		InputFilter.LengthFilter filter = new InputFilter.LengthFilter(5);
		check(filter.getMax() == 5, "LengthFilter.getMax returns configured max");

		Spanned dest = new SimpleSpanned("abc");
		check(filter.filter("de", 0, 2, dest, 3, 3) == null, "input fitting within max returns null");
		CharSequence truncated = filter.filter("defg", 0, 4, dest, 3, 3);
		check("de".equals(truncated.toString()), "input exceeding max is truncated");
		check(filter.filter("XYZ", 0, 3, dest, 1, 3) == null, "replacement frees replaced range");
		Spanned full = new SimpleSpanned("12345");
		CharSequence blocked = filter.filter("x", 0, 1, full, 5, 5);
		check("".equals(blocked.toString()), "full destination blocks additional chars");
		Spanned four = new SimpleSpanned("1234");
		CharSequence splitOnly = filter.filter("\uD83D\uDE00", 0, 2, four, 4, 4);
		check("".equals(splitOnly.toString()), "surrogate pair at boundary is not split");
		Spanned three = new SimpleSpanned("123");
		CharSequence splitAfterChar = filter.filter("a\uD83D\uDE00", 0, 3, three, 3, 3);
		check("a".equals(splitAfterChar.toString()), "keeps preceding BMP char without splitting trailing surrogate pair");
	}

	public static void main(String[] args) throws Exception {
		testViewLayoutParamsAndRequestLayout();
		testTextViewAndEditTextState();
		testLengthFilter();
		System.out.println("ALL EditTextViewTest PASSED");
	}
}
