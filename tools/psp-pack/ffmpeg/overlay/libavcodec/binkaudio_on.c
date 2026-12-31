/* Bink sound: this FFmpeg tree's config.h has it switched off. */
#include "config.h"
#undef CONFIG_BINKAUDIO_DCT_DECODER
#undef CONFIG_BINKAUDIO_RDFT_DECODER
#define CONFIG_BINKAUDIO_DCT_DECODER 1
#define CONFIG_BINKAUDIO_RDFT_DECODER 1
#include "libavcodec/binkaudio.c"
