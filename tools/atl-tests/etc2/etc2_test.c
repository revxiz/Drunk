/* ATL's ETC2/EAC to BC transcoder (src/libandroid/etc2_transcode.c), compiled from the ATL tree.
 * Decoding is checked against hashes of NVIDIA's own decoding of the same pseudo-random blocks
 * (every ETC2 mode turns up in random data); encoding against a software BC decoder. */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "etc2_transcode.h"

#define BLOCKS 4096

static uint64_t state = 0x9E3779B97F4A7C15ull;
static uint8_t next_byte(void)
{
	state ^= state << 13;
	state ^= state >> 7;
	state ^= state << 17;
	return state >> 56;
}

static uint64_t fnv(uint64_t h, const void *data, size_t size)
{
	const uint8_t *p = data;
	for (size_t i = 0; i < size; i++)
		h = (h ^ p[i]) * 0x100000001b3ull;
	return h;
}

/* decoded output of BLOCKS blocks, hashed as NVIDIA's reference was */
static uint64_t decode_hash(enum etc2_kind kind, const uint8_t *blocks)
{
	uint64_t h = 0xcbf29ce484222325ull;
	size_t size = etc2_block_bytes(kind);
	for (int b = 0; b < BLOCKS; b++) {
		const uint8_t *block = blocks + b * size;
		uint8_t rgba[16][4];
		int value[16];
		switch (kind) {
			case ETC2_KIND_RGB8:
			case ETC2_KIND_RGB8A1:
				etc2_decode_rgb(block, rgba, kind == ETC2_KIND_RGB8A1);
				h = fnv(h, rgba, sizeof(rgba));
				break;
			case ETC2_KIND_RGBA8: {
				uint8_t alpha[16];
				etc2_decode_eac8(block, alpha);
				etc2_decode_rgb(block + 8, rgba, false);
				for (int i = 0; i < 16; i++)
					rgba[i][3] = alpha[i];
				h = fnv(h, rgba, sizeof(rgba));
				break;
			}
			default: {
				bool is_signed = kind == ETC2_KIND_R11_SIGNED || kind == ETC2_KIND_RG11_SIGNED;
				etc2_decode_r11(block, value, is_signed);
				h = fnv(h, value, sizeof(value));
				if (kind == ETC2_KIND_RG11 || kind == ETC2_KIND_RG11_SIGNED) {
					etc2_decode_r11(block + 8, value, is_signed);
					h = fnv(h, value, sizeof(value));
				}
			}
		}
	}
	return h;
}

static void bc1_decode(const uint8_t *block, uint8_t out[16][4], bool always_four)
{
	int c0 = block[0] | block[1] << 8, c1 = block[2] | block[3] << 8;
	int p[4][4];
	for (int i = 0; i < 2; i++) {
		int c = i ? c1 : c0;
		p[i][0] = ((c >> 11) << 3) | ((c >> 11) >> 2);
		p[i][1] = (((c >> 5) & 63) << 2) | (((c >> 5) & 63) >> 4);
		p[i][2] = ((c & 31) << 3) | ((c & 31) >> 2);
		p[i][3] = 255;
	}
	bool four = always_four || c0 > c1;
	for (int ch = 0; ch < 3; ch++) {
		p[2][ch] = four ? (2 * p[0][ch] + p[1][ch]) / 3 : (p[0][ch] + p[1][ch]) / 2;
		p[3][ch] = four ? (p[0][ch] + 2 * p[1][ch]) / 3 : 0;
	}
	p[2][3] = 255;
	p[3][3] = four ? 255 : 0;
	uint32_t bits = block[4] | block[5] << 8 | block[6] << 16 | (uint32_t)block[7] << 24;
	for (int i = 0; i < 16; i++)
		for (int ch = 0; ch < 4; ch++)
			out[i][ch] = p[(bits >> (2 * i)) & 3][ch];
}

static void bc4_decode(const uint8_t *block, int out[16], bool is_signed)
{
	int r0 = is_signed ? (int8_t)block[0] : block[0], r1 = is_signed ? (int8_t)block[1] : block[1];
	int p[8] = {r0, r1};
	for (int k = 2; k < 8; k++)
		p[k] = r0 > r1 ? ((8 - k) * r0 + (k - 1) * r1) / 7 : k < 6 ? ((6 - k) * r0 + (k - 1) * r1) / 5 : k == 6 ? (is_signed ? -127 : 0) : (is_signed ? 127 : 255);
	uint64_t bits = 0;
	for (int i = 0; i < 6; i++)
		bits |= (uint64_t)block[2 + i] << (8 * i);
	for (int i = 0; i < 16; i++)
		out[i] = p[(bits >> (3 * i)) & 7];
}

/* PSNR of the transcoded blocks against the ETC2 decode; transparency of punch-through blocks
 * must survive exactly */
static double transcode_psnr(enum etc2_kind kind, const uint8_t *blocks, int *alpha_errors)
{
	size_t size = etc2_block_bytes(kind);
	uint8_t *bc = malloc(BLOCKS * size);
	memcpy(bc, blocks, BLOCKS * size);
	etc2_transcode_blocks(kind, bc, BLOCKS);
	double se = 0;
	long n = 0;
	*alpha_errors = 0;
	for (int b = 0; b < BLOCKS; b++) {
		const uint8_t *src = blocks + b * size, *dst = bc + b * size;
		if (kind == ETC2_KIND_RGB8 || kind == ETC2_KIND_RGB8A1 || kind == ETC2_KIND_RGBA8) {
			uint8_t ref[16][4], got[16][4];
			etc2_decode_rgb(kind == ETC2_KIND_RGBA8 ? src + 8 : src, ref, kind == ETC2_KIND_RGB8A1);
			bc1_decode(kind == ETC2_KIND_RGBA8 ? dst + 8 : dst, got, kind == ETC2_KIND_RGBA8);
			if (kind == ETC2_KIND_RGBA8) {
				uint8_t alpha[16];
				int a[16];
				etc2_decode_eac8(src, alpha);
				bc4_decode(dst, a, false);
				for (int i = 0; i < 16; i++, n++)
					se += (alpha[i] - a[i]) * (alpha[i] - a[i]);
			}
			for (int i = 0; i < 16; i++) {
				if (kind == ETC2_KIND_RGB8A1 && (ref[i][3] == 0) != (got[i][3] == 0)) {
					(*alpha_errors)++;
					continue;
				}
				if (ref[i][3] == 0)
					continue;
				for (int ch = 0; ch < 3; ch++, n++)
					se += (ref[i][ch] - got[i][ch]) * (ref[i][ch] - got[i][ch]);
			}
		} else {
			bool is_signed = kind == ETC2_KIND_R11_SIGNED || kind == ETC2_KIND_RG11_SIGNED;
			int channels = (kind == ETC2_KIND_RG11 || kind == ETC2_KIND_RG11_SIGNED) ? 2 : 1;
			for (int c = 0; c < channels; c++) {
				int ref[16], got[16];
				etc2_decode_r11(src + 8 * c, ref, is_signed);
				bc4_decode(dst + 8 * c, got, is_signed);
				for (int i = 0; i < 16; i++, n++) {
					double r = is_signed ? ref[i] * 127.0 / 1023.0 : ref[i] * 255.0 / 2047.0;
					se += (r - got[i]) * (r - got[i]);
				}
			}
		}
	}
	free(bc);
	double mse = n ? se / n : 0;
	return mse > 0 ? 10 * log10(255.0 * 255.0 / mse) : 99;
}

int main(int argc, char **argv)
{
	/* random blocks are noise, so the PSNR floors only catch an encoder that got worse */
	static const struct {
		enum etc2_kind kind;
		const char *name;
		uint64_t nvidia_hash;
		double min_psnr;
	} kinds[] = {
		{ETC2_KIND_RGB8, "ETC2 RGB8", 0xa8087caaf9ba2d51ull, 18},
		{ETC2_KIND_RGB8A1, "ETC2 RGB8A1", 0x4dbaf62850a88978ull, 21},
		{ETC2_KIND_RGBA8, "ETC2 RGBA8", 0x8be4d07a7f4c2c41ull, 19},
		{ETC2_KIND_R11, "EAC R11", 0xc9310acec6a7dd85ull, 33},
		{ETC2_KIND_R11_SIGNED, "EAC R11 signed", 0x720e7d239c8eb8dbull, 33},
		{ETC2_KIND_RG11, "EAC RG11", 0x4ee56d590384ad0cull, 33},
		{ETC2_KIND_RG11_SIGNED, "EAC RG11 signed", 0x8d51d4d8f8df0ce6ull, 33},
	};
	bool print = argc > 1 && !strcmp(argv[1], "--print");
	int failures = 0;
	for (unsigned k = 0; k < sizeof(kinds) / sizeof(kinds[0]); k++) {
		size_t size = etc2_block_bytes(kinds[k].kind) * BLOCKS;
		uint8_t *blocks = malloc(size);
		for (size_t i = 0; i < size; i++)
			blocks[i] = next_byte();
		uint64_t h = decode_hash(kinds[k].kind, blocks);
		int alpha_errors;
		double psnr = transcode_psnr(kinds[k].kind, blocks, &alpha_errors);
		bool ok = (print || h == kinds[k].nvidia_hash) && psnr >= kinds[k].min_psnr && !alpha_errors;
		printf("%-16s decode %016llx%s, transcoded %.1f dB%s\n", kinds[k].name, (unsigned long long)h,
		       print ? "" : h == kinds[k].nvidia_hash ? " (matches NVIDIA)" : " (DIFFERS FROM NVIDIA)", psnr,
		       alpha_errors ? ", TRANSPARENCY LOST" : "");
		failures += !ok;
		free(blocks);
	}
	printf(failures ? "etc2: %d FAILED\n" : "etc2: all passed\n", failures);
	return failures != 0;
}
