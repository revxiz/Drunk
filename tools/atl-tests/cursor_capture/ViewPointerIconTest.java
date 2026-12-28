package android.view;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;
import sun.misc.Unsafe;

/* Regression test exercising ATL's real android.view.View pointer-icon resolution,
 * caching, hover-enter forced re-application, hover-exit cache reset, setPointerIcon,
 * and map-time refreshPointerIcon (mirroring Roblox's RBXSurfaceView.onResolvePointerIcon). */
public class ViewPointerIconTest {
	static class RecordingView extends View {
		List<String> applied;
		PointerIcon overrideIcon;
		boolean useOverride;

		RecordingView() {
			super(null);
		}

		@Override
		void applyCursor(String cursorName) {
			applied.add(cursorName);
		}

		@Override
		public PointerIcon onResolvePointerIcon(MotionEvent event, int pointerIndex) {
			return useOverride ? overrideIcon : super.onResolvePointerIcon(event, pointerIndex);
		}
	}

	private static RecordingView newView() throws Exception {
		Field f = Unsafe.class.getDeclaredField("theUnsafe");
		f.setAccessible(true);
		Unsafe unsafe = (Unsafe) f.get(null);
		RecordingView v = (RecordingView) unsafe.allocateInstance(RecordingView.class);
		v.applied = new ArrayList<String>();
		v.widget = 42L;
		return v;
	}

	private static void check(boolean cond, String msg) {
		if (!cond)
			throw new AssertionError("FAIL: " + msg);
	}

	public static void main(String[] args) throws Exception {
		Method updatePointerIcon = View.class.getDeclaredMethod("updatePointerIcon", MotionEvent.class);
		updatePointerIcon.setAccessible(true);
		Method refreshPointerIcon = View.class.getDeclaredMethod("refreshPointerIcon");
		refreshPointerIcon.setAccessible(true);

		PointerIcon noneIcon = PointerIcon.getSystemIcon(null, PointerIcon.TYPE_NULL);
		PointerIcon handIcon = PointerIcon.getSystemIcon(null, PointerIcon.TYPE_HAND);
		check("none".equals(noneIcon.getCursorName()), "TYPE_NULL maps to 'none'");
		check("pointer".equals(handIcon.getCursorName()), "TYPE_HAND maps to 'pointer'");

		/* 1) RBXSurfaceView-style onResolvePointerIcon override: map triggers refreshPointerIcon */
		RecordingView rbx = newView();
		rbx.useOverride = true;
		rbx.overrideIcon = noneIcon;
		refreshPointerIcon.invoke(rbx);
		check(rbx.applied.size() == 1 && "none".equals(rbx.applied.get(0)),
		      "refreshPointerIcon applies 'none' on map before any mouse move");

		/* 2) Steady HOVER_MOVE with unchanged cursor does NOT spam native_setCursor */
		MotionEvent hoverMove = new MotionEvent(InputDevice.SOURCE_MOUSE, MotionEvent.ACTION_HOVER_MOVE, 0L, 10f, 10f, 10f, 10f);
		updatePointerIcon.invoke(rbx, hoverMove);
		check(rbx.applied.size() == 1, "steady HOVER_MOVE keeps cache without redundant calls");

		/* 3) HOVER_ENTER MUST force re-apply even if cursor name equals cached value */
		MotionEvent hoverEnter = new MotionEvent(InputDevice.SOURCE_MOUSE, MotionEvent.ACTION_HOVER_ENTER, 0L, 10f, 10f, 10f, 10f);
		updatePointerIcon.invoke(rbx, hoverEnter);
		check(rbx.applied.size() == 2 && "none".equals(rbx.applied.get(1)),
		      "HOVER_ENTER forces re-application to defeat stale compositor arrow");

		/* 4) HOVER_EXIT clears cache so a subsequent HOVER_MOVE re-applies */
		MotionEvent hoverExit = new MotionEvent(InputDevice.SOURCE_MOUSE, MotionEvent.ACTION_HOVER_EXIT, 0L, 0f, 0f, 0f, 0f);
		updatePointerIcon.invoke(rbx, hoverExit);
		check(rbx.applied.size() == 2, "HOVER_EXIT does not apply a cursor directly");
		updatePointerIcon.invoke(rbx, hoverMove);
		check(rbx.applied.size() == 3 && "none".equals(rbx.applied.get(2)),
		      "HOVER_MOVE after HOVER_EXIT re-applies cursor");

		/* 5) setPointerIcon updates cursor immediately when attached (widget != 0) */
		RecordingView plain = newView();
		plain.setPointerIcon(noneIcon);
		check(plain.applied.size() == 1 && "none".equals(plain.applied.get(0)),
		      "setPointerIcon(TYPE_NULL) immediately applies 'none'");
		plain.setPointerIcon(handIcon);
		check(plain.applied.size() == 2 && "pointer".equals(plain.applied.get(1)),
		      "setPointerIcon(TYPE_HAND) immediately applies 'pointer'");
		plain.setPointerIcon(null);
		check(plain.applied.size() == 3 && plain.applied.get(2) == null,
		      "setPointerIcon(null) resets cursor");

		System.out.println("ALL ViewPointerIconTest PASSED");
	}
}
