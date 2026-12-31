/* Stilwater PSP Setup: a small wrapper round FFmpeg's Bink video decoder (LGPL 2.1 or later, like FFmpeg). */
#include <string.h>
#include "libavcodec/avcodec.h"
#include "libavutil/mem.h"
typedef struct { AVCodecContext *c; AVPacket *p; AVFrame *f; int w, h; } SwBink;
void swbink_close(SwBink *b) {
    if (!b) return;
    avcodec_free_context(&b->c); av_packet_free(&b->p); av_frame_free(&b->f); av_free(b);
}
SwBink *swbink_open(int w, int h, unsigned tag, unsigned flags) {
    const AVCodec *d = avcodec_find_decoder_by_name("binkvideo");
    SwBink *b = av_mallocz(sizeof(*b));
    if (!d || !b || !(b->c = avcodec_alloc_context3(d)) || !(b->p = av_packet_alloc()) || !(b->f = av_frame_alloc())) goto bad;
    b->w = w; b->h = h; b->c->width = w; b->c->height = h; b->c->codec_tag = tag; b->c->thread_count = 1;
    if (!(b->c->extradata = av_mallocz(4 + AV_INPUT_BUFFER_PADDING_SIZE))) goto bad;
    memcpy(b->c->extradata, &flags, 4); b->c->extradata_size = 4;
    if (avcodec_open2(b->c, d, NULL) >= 0) return b;
bad:
    swbink_close(b); return NULL;
}
/* one video packet in, one tight YUV 4:2:0 picture out (w*h + 2 * (w+1)/2*(h+1)/2 bytes); 0 = ok */
int swbink_frame(SwBink *b, const unsigned char *data, int n, unsigned char *out) {
    int r, k, y;
    if ((r = av_new_packet(b->p, n)) < 0) return r;
    memcpy(b->p->data, data, n); b->p->flags |= AV_PKT_FLAG_KEY;
    r = avcodec_send_packet(b->c, b->p); av_packet_unref(b->p);
    if (r < 0 || (r = avcodec_receive_frame(b->c, b->f)) < 0) return r;
    for (k = 0; k < 3; k++) {
        int w = k ? (b->w + 1) / 2 : b->w, h = k ? (b->h + 1) / 2 : b->h;
        for (y = 0; y < h; y++, out += w) memcpy(out, b->f->data[k] + y * b->f->linesize[k], w);
    }
    av_frame_unref(b->f); return 0;
}
SwBink *swbink_audio_open(int rate, int channels, int dct, unsigned tag) {
    const AVCodec *d = avcodec_find_decoder_by_name(dct ? "binkaudio_dct" : "binkaudio_rdft");
    SwBink *b = av_mallocz(sizeof(*b));
    if (!d || !b || !(b->c = avcodec_alloc_context3(d)) || !(b->p = av_packet_alloc()) || !(b->f = av_frame_alloc())) goto bad;
    b->c->sample_rate = rate; b->c->channels = channels;
    if (!(b->c->extradata = av_mallocz(4 + AV_INPUT_BUFFER_PADDING_SIZE))) goto bad;
    memcpy(b->c->extradata, &tag, 4); b->c->extradata_size = 4;
    if (avcodec_open2(b->c, d, NULL) >= 0) return b;
bad:
    swbink_close(b); return NULL;
}
/* one sound packet in (with its leading size word), interleaved floats out; returns the number of floats or < 0 */
int swbink_audio(SwBink *b, const unsigned char *data, int n, float *out, int cap) {
    int r, at = 0, i, k, ch = b->c->channels;
    if ((r = av_new_packet(b->p, n)) < 0) return r;
    memcpy(b->p->data, data, n);
    r = avcodec_send_packet(b->c, b->p); av_packet_unref(b->p);
    if (r < 0) return r;
    while (avcodec_receive_frame(b->c, b->f) >= 0) {
        int m = b->f->nb_samples;
        if (at + m * ch > cap) { av_frame_unref(b->f); return -1; }
        if (b->c->sample_fmt == AV_SAMPLE_FMT_FLTP) {
            for (i = 0; i < m; i++) for (k = 0; k < ch; k++) out[at++] = ((float *)b->f->extended_data[k])[i];
        } else { memcpy(out + at, b->f->data[0], m * ch * sizeof(float)); at += m * ch; }
        av_frame_unref(b->f);
    }
    return at;
}
