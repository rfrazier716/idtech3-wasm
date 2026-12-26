/* Reference arm for the cinematics check: the RoQ decoder
 * region extracted from engine/code/client/cl_cin.c by
 * check.py (tables, types, DPCM, codebook, quad decode,
 * motion compensation), with the engine surface it names
 * stubbed below. The chunk walk in main mirrors
 * RoQInterrupt's dispatch for the chunks fixtures use; the
 * decoder bodies under comparison are the extracted C. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned char byte;
typedef int qboolean;
typedef int e_status;
typedef int fileHandle_t;
#define qtrue 1
#define qfalse 0
#define MAX_OSPATH 256
#define GLHW_RAGEPRO 1
#define LittleLong(x) (x)

static void Com_Printf(const char *fmt, ...) { (void)fmt; }

static struct {
	struct {
		int hardwareType;
		int maxTextureSize;
	} glconfig;
} cls;

#include "cin_extract.c"

static short pending[1 << 20];
static long pending_count;

static void print_frame(void)
{
	long w = cinTable[0].CIN_WIDTH;
	long h = cinTable[0].CIN_HEIGHT;
	long i;
	printf("frame %ld %ld\n", w, h);
	for (i = 0; i < w * h * 4; i++)
		printf("%02x", cinTable[0].buf[i]);
	printf("\npcm %ld", pending_count);
	for (i = 0; i < pending_count; i++)
		printf(" %d", pending[i]);
	printf("\n");
	pending_count = 0;
}

int main(int argc, char **argv)
{
	FILE *f;
	long length;
	byte *bytes;
	long cursor;
	short sbuf[32768];

	if (argc != 2)
		return 2;
	f = fopen(argv[1], "rb");
	if (!f)
		return 2;
	fseek(f, 0, SEEK_END);
	length = ftell(f);
	fseek(f, 0, SEEK_SET);
	bytes = malloc(length);
	if (fread(bytes, 1, length, f) != (size_t)length)
		return 2;
	fclose(f);

	if (length < 8 || bytes[0] + bytes[1] * 256 != 0x1084) {
		printf("error BadMagic\n");
		return 0;
	}
	currentHandle = 0;
	cls.glconfig.maxTextureSize = 4096;
	initRoQ();
	cinTable[0].numQuads = -1;
	cursor = 8;
	while (cursor < length) {
		long id = bytes[cursor] + bytes[cursor + 1] * 256;
		long size = bytes[cursor + 2] + bytes[cursor + 3] * 256 +
			bytes[cursor + 4] * 65536;
		long flags = bytes[cursor + 6] + bytes[cursor + 7] * 256;
		byte *payload = bytes + cursor + 8;
		cursor += 8 + size;
		switch (id) {
		case ROQ_QUAD_INFO:
			if (cinTable[0].numQuads == -1) {
				readQuadInfo(payload);
				setupQuad(0, 0);
			}
			if (cinTable[0].numQuads != 1)
				cinTable[0].numQuads = 0;
			break;
		case ROQ_CODEBOOK:
			decodeCodeBook(payload, (unsigned short)flags);
			break;
		case ZA_SOUND_MONO: {
			long ssize = RllDecodeMonoToStereo(payload, sbuf, size, 0,
				(unsigned short)flags);
			memcpy(pending + pending_count, sbuf, ssize * 2 * sizeof(short));
			pending_count += ssize * 2;
			break;
		}
		case ZA_SOUND_STEREO: {
			long ssize = RllDecodeStereoToStereo(payload, sbuf, size, 0,
				(unsigned short)flags);
			memcpy(pending + pending_count, sbuf, ssize * 2 * sizeof(short));
			pending_count += ssize * 2;
			break;
		}
		case ROQ_QUAD_VQ: {
			signed char f0 = (signed char)bytes[cursor - size - 1];
			signed char f1 = (signed char)bytes[cursor - size - 2];
			if ((cinTable[0].numQuads & 1)) {
				cinTable[0].normalBuffer0 = cinTable[0].t[1];
				RoQPrepMcomp(f0, f1);
				cinTable[0].VQ1((byte *)cin.qStatus[1], payload);
				cinTable[0].buf = cin.linbuf + cinTable[0].screenDelta;
			} else {
				cinTable[0].normalBuffer0 = cinTable[0].t[0];
				RoQPrepMcomp(f0, f1);
				cinTable[0].VQ0((byte *)cin.qStatus[0], payload);
				cinTable[0].buf = cin.linbuf;
			}
			if (cinTable[0].numQuads == 0) {
				memcpy(cin.linbuf + cinTable[0].screenDelta, cin.linbuf,
					cinTable[0].samplesPerLine * cinTable[0].ysize);
			}
			cinTable[0].numQuads++;
			print_frame();
			break;
		}
		case ROQ_QUAD_JPEG:
		case ROQ_QUAD_HANG:
			break;
		case ROQ_PACKET:
			cursor -= size;
			break;
		default:
			printf("error BadMagic\n");
			return 0;
		}
	}
	printf("done\n");
	return 0;
}
