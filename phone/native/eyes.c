#include <libavcodec/avcodec.h>
#include <libavutil/mem.h>
#include <libavutil/pixdesc.h>

#include "film.h"

#define FINE 14
#define EDGE 8
#define LARGEST_SIDE 16384

struct yp_eyes {
    AVCodecContext *codec;
    AVPacket *packet;
};

typedef struct tint {
    int32_t light;
    int32_t dark;
    int32_t middle;
    int32_t red;
    int32_t green_blue;
    int32_t green_red;
    int32_t blue;
} tint;

static const uint8_t ORDER[EDGE][EDGE] = {
    {0, 32, 8, 40, 2, 34, 10, 42},
    {48, 16, 56, 24, 50, 18, 58, 26},
    {12, 44, 4, 36, 14, 46, 6, 38},
    {60, 28, 52, 20, 62, 30, 54, 22},
    {3, 35, 11, 43, 1, 33, 9, 41},
    {51, 19, 59, 27, 49, 17, 57, 25},
    {15, 47, 7, 39, 13, 45, 5, 37},
    {63, 31, 55, 23, 61, 29, 53, 21},
};

yp_eyes *yp_eyes_new(const yp_sight *sight) {
    const AVCodec *codec = avcodec_find_decoder(yp_codec_of(sight->kind));
    yp_eyes *eyes = codec ? av_mallocz(sizeof(*eyes)) : NULL;
    if (!eyes) return NULL;
    eyes->packet = av_packet_alloc();
    eyes->codec = avcodec_alloc_context3(codec);
    int fine = eyes->packet && eyes->codec;
    if (fine && sight->setup && sight->size > 0) {
        eyes->codec->extradata = av_mallocz((size_t)sight->size + AV_INPUT_BUFFER_PADDING_SIZE);
        fine = eyes->codec->extradata != NULL;
        if (fine) {
            memcpy(eyes->codec->extradata, sight->setup, sight->size);
            eyes->codec->extradata_size = sight->size;
        }
    }
    if (fine) {
        eyes->codec->codec_tag = sight->tag;
        eyes->codec->width = eyes->codec->coded_width = sight->width;
        eyes->codec->height = eyes->codec->coded_height = sight->height;
        eyes->codec->pkt_timebase = (AVRational){1, AV_TIME_BASE};
        eyes->codec->thread_count = sight->threads;
        fine = avcodec_open2(eyes->codec, codec, NULL) >= 0;
    }
    if (fine) return eyes;
    yp_eyes_free(eyes);
    return NULL;
}

void yp_eyes_free(yp_eyes *eyes) {
    if (!eyes) return;
    av_packet_free(&eyes->packet);
    avcodec_free_context(&eyes->codec);
    av_free(eyes);
}

void yp_eyes_flush(yp_eyes *eyes) {
    avcodec_flush_buffers(eyes->codec);
}

int yp_eyes_send(yp_eyes *eyes, const uint8_t *bytes, int32_t size, int64_t at_us, int32_t stamped) {
    int code = 0;
    if (bytes) {
        code = av_new_packet(eyes->packet, size);
        if (code < 0) return YV_FAIL;
        memcpy(eyes->packet->data, bytes, size);
        if (stamped) eyes->packet->pts = at_us;
        else eyes->packet->dts = at_us;
    }
    code = avcodec_send_packet(eyes->codec, bytes ? eyes->packet : NULL);
    av_packet_unref(eyes->packet);
    if (code == AVERROR(EAGAIN)) return YV_WAIT;
    if (code == AVERROR(ENOMEM)) return YV_FAIL;
    return YV_OK;
}

int yp_eyes_take(yp_eyes *eyes, yv_frame **out, int64_t *at_us) {
    *out = NULL;
    AVFrame *frame = av_frame_alloc();
    if (!frame) return YV_FAIL;
    int code = avcodec_receive_frame(eyes->codec, frame);
    if (code < 0) {
        av_frame_free(&frame);
        if (code == AVERROR(EAGAIN)) return YV_WAIT;
        return code == AVERROR_EOF ? YV_END : YV_FAIL;
    }
    *at_us = frame->best_effort_timestamp != AV_NOPTS_VALUE ? frame->best_effort_timestamp : 0;
    *out = frame;
    return YV_OK;
}

static int32_t fixed(double value) {
    return (int32_t)lrint(value * (1 << FINE));
}

static tint tint_of(const AVFrame *frame, int depth) {
    double red = 0.2126, blue = 0.0722;
    enum AVColorSpace space = frame->colorspace;
    int old = space == AVCOL_SPC_BT470BG || space == AVCOL_SPC_SMPTE170M;
    if (old || (space == AVCOL_SPC_UNSPECIFIED && frame->height <= 576)) red = 0.299, blue = 0.114;
    if (space == AVCOL_SPC_BT2020_NCL) red = 0.2627, blue = 0.0593;
    double green = 1 - red - blue;
    int whole = frame->color_range == AVCOL_RANGE_JPEG;
    int more = 1 << (depth - 8);
    double light = whole ? 255. / ((1 << depth) - 1) : 255. / (219 * more);
    double color = (whole ? 255. / ((1 << depth) - 1) : 255. / (224 * more)) / 8;
    return (tint){
        .light = fixed(light),
        .dark = whole ? 0 : 16 * more,
        .middle = 8 << (depth - 1),
        .red = fixed(2 * (1 - red) * color),
        .green_blue = fixed(2 * blue * (1 - blue) / green * color),
        .green_red = fixed(2 * red * (1 - red) / green * color),
        .blue = fixed(2 * (1 - blue) * color),
    };
}

static void load(const uint8_t *from, int wide, int count, int32_t *restrict to) {
    if (wide) {
        const uint16_t *row = (const uint16_t *)from;
        for (int x = 0; x < count; x++) to[x] = row[x];
    } else {
        for (int x = 0; x < count; x++) to[x] = from[x];
    }
}

static void spread(const int32_t *restrict near, const int32_t *restrict far, int half, int width, int32_t *restrict to) {
    if (!half) {
        for (int x = 0; x < width; x++) to[x] = 2 * (3 * near[x] + far[x]);
        return;
    }
    int last = (width + 1) / 2 - 1;
    for (int x = 0; x < width / 2; x++) {
        int next = x < last ? x + 1 : last;
        int32_t here = 3 * near[x] + far[x];
        to[2 * x] = 2 * here;
        to[2 * x + 1] = here + 3 * near[next] + far[next];
    }
    if (width & 1) to[width - 1] = 2 * (3 * near[last] + far[last]);
}

static uint32_t whole(int32_t value) {
    value >>= FINE;
    return (uint32_t)(value < 0 ? 0 : value > 255 ? 255 : value);
}

static void paint(
    const tint *look, const int32_t *restrict light, const int32_t *restrict blue, const int32_t *restrict red,
    const int32_t *restrict noise, int width, uint32_t *restrict to
) {
    for (int x = 0; x < width; x++) {
        int32_t base = (light[x] - look->dark) * look->light + noise[x];
        int32_t cb = blue[x] - look->middle, cr = red[x] - look->middle;
        to[x] = whole(base + cr * look->red) | whole(base - cb * look->green_blue - cr * look->green_red) << 8 |
                whole(base + cb * look->blue) << 16 | 0xff000000u;
    }
}

static int drawable(const AVPixFmtDescriptor *about) {
    if (!about || about->nb_components < 3 || !(about->flags & AV_PIX_FMT_FLAG_PLANAR)) return 0;
    if (about->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_BE | AV_PIX_FMT_FLAG_HWACCEL)) return 0;
    if (about->log2_chroma_w > 1 || about->log2_chroma_h > 1) return 0;
    int depth = about->comp[0].depth;
    if (depth < 8 || depth > 12) return 0;
    for (int at = 0; at < 3; at++)
        if (about->comp[at].plane != at || about->comp[at].step != (depth > 8 ? 2 : 1) || about->comp[at].shift) return 0;
    return 1;
}

int yp_draw(const yv_frame *frame, const yp_paper *paper) {
    const AVPixFmtDescriptor *about = av_pix_fmt_desc_get(frame->format);
    int width = FFMIN(frame->width, paper->width), height = FFMIN(frame->height, paper->height);
    if (!drawable(about) || width <= 0 || height <= 0 || width > LARGEST_SIDE) return YV_FAIL;
    int depth = about->comp[0].depth, half = about->log2_chroma_w, low = about->log2_chroma_h;
    int chroma = half ? (width + 1) / 2 : width, rows = low ? (frame->height + 1) / 2 : frame->height;
    size_t room = (size_t)FFALIGN(width, 16);
    int32_t *lines = av_malloc(room * 8 * sizeof(*lines));
    if (!lines) return YV_FAIL;
    int32_t *light = lines, *blue = lines + room, *red = lines + room * 2, *noise = lines + room * 3;
    int32_t *part[2][2] = {{lines + room * 4, lines + room * 5}, {lines + room * 6, lines + room * 7}};
    tint look = tint_of(frame, depth);
    for (int y = 0; y < height; y++) {
        int near = y >> low;
        int far = low ? av_clip(y & 1 ? near + 1 : near - 1, 0, rows - 1) : near;
        load(frame->data[0] + (ptrdiff_t)y * frame->linesize[0], depth > 8, width, light);
        for (int at = 0; at < 2; at++) {
            const uint8_t *plane = frame->data[at + 1];
            int stride = frame->linesize[at + 1];
            load(plane + (ptrdiff_t)near * stride, depth > 8, chroma, part[at][0]);
            load(plane + (ptrdiff_t)far * stride, depth > 8, chroma, part[at][1]);
            spread(part[at][0], part[at][1], half, width, at ? red : blue);
        }
        for (int x = 0; x < width; x++)
            noise[x] = depth > 8 ? (2 * ORDER[y & (EDGE - 1)][x & (EDGE - 1)] + 1) << (FINE - 7) : 1 << (FINE - 1);
        paint(&look, light, blue, red, noise, width, (uint32_t *)(paper->pixels + (ptrdiff_t)y * paper->stride));
    }
    av_free(lines);
    return YV_OK;
}
