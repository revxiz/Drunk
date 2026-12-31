/* Regression tests for ATL EditText pure-C logic (edittext_logic.h). */

#include <assert.h>
#include <stdbool.h>
#include <stdio.h>

#include "widgets/edittext_logic.h"

static void test_utf8_utf16_offsets(void)
{
	assert(atl_utf8_cp_to_utf16(NULL, 3) == 0);
	assert(atl_utf16_to_utf8_cp(NULL, 3) == 0);
	assert(atl_utf8_to_utf16_len(NULL) == 0);
	assert(atl_utf8_cp_to_utf16("", 5) == 0);
	assert(atl_utf16_to_utf8_cp("", 5) == 0);
	assert(atl_utf8_cp_to_utf16("abc", -2) == 0);
	assert(atl_utf16_to_utf8_cp("abc", -2) == 0);
	assert(atl_utf8_cp_to_utf16("abc", 99) == 3);
	assert(atl_utf16_to_utf8_cp("abc", 99) == 3);

	assert(atl_utf8_to_utf16_len("hello") == 5);
	for (int i = 0; i <= 5; i++) {
		assert(atl_utf8_cp_to_utf16("hello", i) == i);
		assert(atl_utf16_to_utf8_cp("hello", i) == i);
	}

	const char *bmp = "caf\xC3\xA9\xE6\x97\xA5";
	assert(atl_utf8_to_utf16_len(bmp) == 5);
	assert(atl_utf8_cp_to_utf16(bmp, 4) == 4);
	assert(atl_utf8_cp_to_utf16(bmp, 5) == 5);
	assert(atl_utf16_to_utf8_cp(bmp, 4) == 4);
	assert(atl_utf16_to_utf8_cp(bmp, 5) == 5);

	const char *emoji = "a\xF0\x9F\x98\x80""b";
	assert(atl_utf8_to_utf16_len(emoji) == 4);
	assert(atl_utf8_cp_to_utf16(emoji, 0) == 0);
	assert(atl_utf8_cp_to_utf16(emoji, 1) == 1);
	assert(atl_utf8_cp_to_utf16(emoji, 2) == 3);
	assert(atl_utf8_cp_to_utf16(emoji, 3) == 4);
	assert(atl_utf16_to_utf8_cp(emoji, 0) == 0);
	assert(atl_utf16_to_utf8_cp(emoji, 1) == 1);
	assert(atl_utf16_to_utf8_cp(emoji, 2) == 1);
	assert(atl_utf16_to_utf8_cp(emoji, 3) == 2);
	assert(atl_utf16_to_utf8_cp(emoji, 4) == 3);

	const char *bad = "\xFF\xFE""x";
	assert(atl_utf8_to_utf16_len(bad) == 3);
	assert(atl_utf8_cp_to_utf16(bad, 3) == 3);

	printf("PASS: test_utf8_utf16_offsets\n");
}

static void test_text_diff_utf16(void)
{
	int start, before, count;

	atl_text_diff_utf16(NULL, NULL, &start, &before, &count);
	assert(start == 0 && before == 0 && count == 0);

	atl_text_diff_utf16("hello", "hello", &start, &before, &count);
	assert(start == 5 && before == 0 && count == 0);

	atl_text_diff_utf16("", "h", &start, &before, &count);
	assert(start == 0 && before == 0 && count == 1);

	atl_text_diff_utf16("hell", "hello", &start, &before, &count);
	assert(start == 4 && before == 0 && count == 1);

	atl_text_diff_utf16("ello", "hello", &start, &before, &count);
	assert(start == 0 && before == 0 && count == 1);

	atl_text_diff_utf16("hello world", "hello BIG world", &start, &before, &count);
	assert(start == 6 && before == 0 && count == 4);

	atl_text_diff_utf16("hello", "hell", &start, &before, &count);
	assert(start == 4 && before == 1 && count == 0);

	atl_text_diff_utf16("hello world", "helloworld", &start, &before, &count);
	assert(start == 5 && before == 1 && count == 0);

	atl_text_diff_utf16("hello world", "hello roblox", &start, &before, &count);
	assert(start == 6 && before == 5 && count == 6);

	atl_text_diff_utf16("hello", "", &start, &before, &count);
	assert(start == 0 && before == 5 && count == 0);

	atl_text_diff_utf16("aa", "aaa", &start, &before, &count);
	assert(start == 2 && before == 0 && count == 1);

	atl_text_diff_utf16("aaa", "aa", &start, &before, &count);
	assert(start == 2 && before == 1 && count == 0);

	atl_text_diff_utf16("hi ", "hi \xF0\x9F\x98\x80", &start, &before, &count);
	assert(start == 3 && before == 0 && count == 2);

	atl_text_diff_utf16("hi \xF0\x9F\x98\x80!", "hi !", &start, &before, &count);
	assert(start == 3 && before == 2 && count == 0);

	/* U+4E00 (E4 B8 80) vs U+4F00 (E4 BC 80) share a trailing UTF-8 continuation byte. */
	atl_text_diff_utf16("\xE4\xB8\x80", "\xE4\xBC\x80", &start, &before, &count);
	assert(start == 0 && before == 1 && count == 1);

	printf("PASS: test_text_diff_utf16\n");
}

static void test_input_type_and_gravity(void)
{
	assert(atl_input_type_is_password(ATL_TYPE_CLASS_TEXT | ATL_TYPE_TEXT_VARIATION_PASSWORD));
	assert(atl_input_type_is_password(ATL_TYPE_CLASS_TEXT | ATL_TYPE_TEXT_VARIATION_WEB_PASSWORD));
	assert(atl_input_type_is_password(ATL_TYPE_CLASS_NUMBER | ATL_TYPE_NUMBER_VARIATION_PASSWORD));
	assert(!atl_input_type_is_password(ATL_TYPE_CLASS_TEXT | ATL_TYPE_TEXT_VARIATION_VISIBLE_PASSWORD));
	assert(!atl_input_type_is_password(ATL_TYPE_CLASS_TEXT));
	assert(!atl_input_type_is_password(ATL_TYPE_CLASS_TEXT | ATL_TYPE_TEXT_FLAG_MULTI_LINE));
	assert(!atl_input_type_is_password(0));

	assert(atl_input_type_is_multiline(ATL_TYPE_CLASS_TEXT | ATL_TYPE_TEXT_FLAG_MULTI_LINE));
	assert(!atl_input_type_is_multiline(ATL_TYPE_CLASS_TEXT));
	assert(!atl_input_type_is_multiline(0));

	assert(atl_gravity_to_xalign(ATL_GRAVITY_LEFT) == 0.0f);
	assert(atl_gravity_to_xalign(ATL_GRAVITY_CENTER_HORIZONTAL) == 0.5f);
	assert(atl_gravity_to_xalign(ATL_GRAVITY_RIGHT) == 1.0f);
	assert(atl_gravity_to_xalign(0x11) == 0.5f);
	assert(atl_gravity_to_xalign(0x30 | ATL_GRAVITY_LEFT) == 0.0f);
	assert(atl_gravity_to_xalign(0x50 | ATL_GRAVITY_RIGHT) == 1.0f);
	assert(atl_gravity_to_xalign(0) == 0.0f);

	printf("PASS: test_input_type_and_gravity\n");
}

int main(void)
{
	test_utf8_utf16_offsets();
	test_text_diff_utf16();
	test_input_type_and_gravity();
	printf("ALL edittext_logic_test PASSED\n");
	return 0;
}
