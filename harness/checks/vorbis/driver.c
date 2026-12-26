/* C arm for the vorbis check: decodes a fixture with the
 * in-tree libvorbis through vorbisfile and prints
 * interleaved i16 samples, one per line, in the Rust
 * arm's format. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vorbis/vorbisfile.h"

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    FILE *file = fopen(argv[1], "rb");
    if (!file) return 2;
    OggVorbis_File vf;
    if (ov_open(file, &vf, NULL, 0) < 0) {
        printf("error BadMagic\n");
        return 0;
    }
    vorbis_info *info = ov_info(&vf, -1);
    printf("info %d %ld\n", info->channels, info->rate);
    char buffer[8192];
    int bitstream = 0;
    for (;;) {
        long got = ov_read(&vf, buffer, sizeof(buffer), 0, 2, 1, &bitstream);
        if (got == 0) break;
        if (got < 0) {
            printf("error BadPacket\n");
            ov_clear(&vf);
            return 0;
        }
        short *samples = (short *)buffer;
        for (long i = 0; i < got / 2; i++) {
            printf("%d\n", samples[i]);
        }
    }
    printf("done\n");
    ov_clear(&vf);
    return 0;
}
