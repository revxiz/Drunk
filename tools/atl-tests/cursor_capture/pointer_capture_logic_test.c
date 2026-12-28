/* Regression tests for ATL pointer-capture state machine, sub-pixel accumulator,
 * and viewport edge clamping (pointer_capture_logic.h). */

#include <assert.h>
#include <math.h>
#include <stdbool.h>
#include <stdio.h>

#include "views/pointer_capture_logic.h"

static void test_subpixel_accumulator(void)
{
	struct atl_rel_accum acc;
	atl_rel_accum_reset(&acc);
	float dx = 0, dy = 0;

	/* Small positive sub-pixel steps accumulate until reaching 1.0 */
	assert(!atl_rel_accum_step(&acc, 0.3, 0.0, &dx, &dy));
	assert(!atl_rel_accum_step(&acc, 0.3, 0.0, &dx, &dy));
	assert(!atl_rel_accum_step(&acc, 0.3, 0.0, &dx, &dy));
	assert(atl_rel_accum_step(&acc, 0.3, 0.0, &dx, &dy));
	assert(dx == 1.0f && dy == 0.0f);
	assert(fabs(acc.rem_x - 0.2) < 1e-9);

	/* Negative sub-pixel steps accumulate symmetrically toward -1.0 */
	atl_rel_accum_reset(&acc);
	assert(!atl_rel_accum_step(&acc, 0.0, -0.4, &dx, &dy));
	assert(!atl_rel_accum_step(&acc, 0.0, -0.4, &dx, &dy));
	assert(atl_rel_accum_step(&acc, 0.0, -0.4, &dx, &dy));
	assert(dx == 0.0f && dy == -1.0f);
	assert(fabs(acc.rem_y - (-0.2)) < 1e-9);

	/* Opposite signs cancel cleanly without phantom jumps */
	atl_rel_accum_reset(&acc);
	assert(!atl_rel_accum_step(&acc, 0.6, -0.6, &dx, &dy));
	assert(!atl_rel_accum_step(&acc, -0.6, 0.6, &dx, &dy));
	assert(fabs(acc.rem_x) < 1e-9 && fabs(acc.rem_y) < 1e-9);

	/* Multi-pixel fractional delta emits integer part and retains fraction */
	atl_rel_accum_reset(&acc);
	assert(atl_rel_accum_step(&acc, 3.75, -2.25, &dx, &dy));
	assert(dx == 3.0f && dy == -2.0f);
	assert(atl_rel_accum_step(&acc, 0.5, -0.75, &dx, &dy));
	assert(dx == 1.0f && dy == -1.0f);
	assert(fabs(acc.rem_x - 0.25) < 1e-9 && fabs(acc.rem_y) < 1e-9);

	/* Reset discards carried remainder (called on locked/unlocked transitions) */
	atl_rel_accum_reset(&acc);
	assert(acc.rem_x == 0.0 && acc.rem_y == 0.0);

	printf("PASS: test_subpixel_accumulator\n");
}

static void test_viewport_clamping(void)
{
	double x, y;

	/* Right/bottom edge at exact W / H must clamp strictly inside [0, W-1] x [0, H-1] */
	x = 1920.0; y = 1080.0;
	atl_clamp_to_viewport(&x, &y, 1920, 1080);
	assert(x == 1919.0 && y == 1079.0);

	/* Negative coordinates clamp to 0 */
	x = -5.5; y = -0.1;
	atl_clamp_to_viewport(&x, &y, 1920, 1080);
	assert(x == 0.0 && y == 0.0);

	/* Interior coordinates stay untouched */
	x = 412.25; y = 300.75;
	atl_clamp_to_viewport(&x, &y, 1920, 1080);
	assert(x == 412.25 && y == 300.75);

	/* Zero/unallocated dimensions do not corrupt coordinates */
	x = 50.0; y = 60.0;
	atl_clamp_to_viewport(&x, &y, 0, 0);
	assert(x == 50.0 && y == 60.0);

	printf("PASS: test_viewport_clamping\n");
}

static void test_capture_state_machine(void)
{
	/* Non-Roblox app (ROBLOX_MOUSE_UNKNOWN): never interferes */
	assert(atl_capture_decide_sync(false, false, true, ROBLOX_MOUSE_UNKNOWN) == ATL_CAPTURE_NONE);
	assert(atl_capture_decide_sync(true, true, true, ROBLOX_MOUSE_UNKNOWN) == ATL_CAPTURE_NONE);
	assert(atl_capture_decide_sync(true, true, false, ROBLOX_MOUSE_UNKNOWN) == ATL_CAPTURE_NONE);

	/* Shift-Lock enabled from DEFAULT while window active -> lock with requested=true */
	assert(atl_capture_decide_sync(false, false, true, ROBLOX_MOUSE_LOCK_CENTER) == ATL_CAPTURE_LOCK_REQUESTED);
	/* Already locked with requested=true in LOCK_CENTER -> steady */
	assert(atl_capture_decide_sync(true, true, true, ROBLOX_MOUSE_LOCK_CENTER) == ATL_CAPTURE_NONE);

	/* Right-drag enabled from DEFAULT -> lock with requested=false (follow_app) */
	assert(atl_capture_decide_sync(false, false, true, ROBLOX_MOUSE_LOCK_CURRENT_POSITION) == ATL_CAPTURE_LOCK_FOLLOW);
	/* Already locked with requested=false in LOCK_CURRENT_POSITION -> steady */
	assert(atl_capture_decide_sync(true, false, true, ROBLOX_MOUSE_LOCK_CURRENT_POSITION) == ATL_CAPTURE_NONE);

	/* Seamless promotion: right-drag (follow) -> Shift-Lock (LockCenter) */
	assert(atl_capture_decide_sync(true, false, true, ROBLOX_MOUSE_LOCK_CENTER) == ATL_CAPTURE_PROMOTE);

	/* Seamless demotion: Shift-Lock (LockCenter) -> right-drag (LockCurrentPosition) */
	assert(atl_capture_decide_sync(true, true, true, ROBLOX_MOUSE_LOCK_CURRENT_POSITION) == ATL_CAPTURE_DEMOTE);

	/* Release immediately on DEFAULT (whether Shift-Lock or right-drag) */
	assert(atl_capture_decide_sync(true, true, true, ROBLOX_MOUSE_DEFAULT) == ATL_CAPTURE_RELEASE);
	assert(atl_capture_decide_sync(true, false, true, ROBLOX_MOUSE_DEFAULT) == ATL_CAPTURE_RELEASE);
	assert(atl_capture_decide_sync(false, false, true, ROBLOX_MOUSE_DEFAULT) == ATL_CAPTURE_NONE);

	/* Window loses focus -> release if locked, refuse lock if unlocked */
	assert(atl_capture_decide_sync(true, true, false, ROBLOX_MOUSE_LOCK_CENTER) == ATL_CAPTURE_RELEASE);
	assert(atl_capture_decide_sync(true, false, false, ROBLOX_MOUSE_LOCK_CURRENT_POSITION) == ATL_CAPTURE_RELEASE);
	assert(atl_capture_decide_sync(false, false, false, ROBLOX_MOUSE_LOCK_CENTER) == ATL_CAPTURE_NONE);
	assert(atl_capture_decide_sync(false, false, false, ROBLOX_MOUSE_LOCK_CURRENT_POSITION) == ATL_CAPTURE_NONE);

	printf("PASS: test_capture_state_machine\n");
}

static void test_pending_lock_and_motion_selection(void)
{
	/* Pending lock (has_view && !active) must never intercept events */
	assert(!atl_capture_should_intercept(false, false));
	assert(!atl_capture_should_intercept(true, false));
	assert(!atl_capture_should_intercept(false, true));
	assert(atl_capture_should_intercept(true, true));

	/* Pending-lock timeout triggers only when a view is waiting on the compositor */
	const long long timeout_us = 500000;
	assert(!atl_capture_pending_timed_out(false, false, 1000000, 2000000, timeout_us));
	assert(!atl_capture_pending_timed_out(true, true, 1000000, 2000000, timeout_us));
	assert(!atl_capture_pending_timed_out(true, false, 0, 2000000, timeout_us));
	assert(!atl_capture_pending_timed_out(true, false, 1000000, 1499999, timeout_us));
	assert(atl_capture_pending_timed_out(true, false, 1000000, 1500000, timeout_us));
	assert(atl_capture_pending_timed_out(true, false, 1000000, 2000000, timeout_us));

	/* Motion selection defaults to compositor-scaled dx/dy; raw mode selects unaccelerated deltas */
	double mx = 0.0, my = 0.0;
	atl_capture_select_motion(4.5, -2.25, 1.5, -0.75, false, &mx, &my);
	assert(mx == 4.5 && my == -2.25);
	atl_capture_select_motion(4.5, -2.25, 1.5, -0.75, true, &mx, &my);
	assert(mx == 1.5 && my == -0.75);

	printf("PASS: test_pending_lock_and_motion_selection\n");
}

int main(void)
{
	test_subpixel_accumulator();
	test_viewport_clamping();
	test_capture_state_machine();
	test_pending_lock_and_motion_selection();
	printf("ALL pointer_capture_logic_test PASSED\n");
	return 0;
}
