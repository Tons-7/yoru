#include "../../desktop/native/av.c"

#include <libavcodec/bsf.h>

#include "film.h"

struct yp_feed {
    AVBSFContext *filter;
    AVPacket *held;
    double start;
    double last;
};

static const enum AVCodecID NEWER[] = {
    [YP_H264] = AV_CODEC_ID_H264,
    [YP_HEVC] = AV_CODEC_ID_HEVC,
    [YP_AV1] = AV_CODEC_ID_AV1,
    [YP_VP9] = AV_CODEC_ID_VP9,
};

static const enum AVCodecID OLDER[] = {
    AV_CODEC_ID_MPEG4, AV_CODEC_ID_MSMPEG4V1, AV_CODEC_ID_MSMPEG4V2, AV_CODEC_ID_MSMPEG4V3, AV_CODEC_ID_H263,
    AV_CODEC_ID_FLV1, AV_CODEC_ID_WMV1, AV_CODEC_ID_WMV2, AV_CODEC_ID_WMV3, AV_CODEC_ID_VC1,
    AV_CODEC_ID_MPEG1VIDEO, AV_CODEC_ID_MPEG2VIDEO, AV_CODEC_ID_THEORA, AV_CODEC_ID_VP8,
};

static int32_t kind_of(enum AVCodecID id) {
    for (int at = YP_H264; at <= YP_VP9; at++)
        if (NEWER[at] == id) return at;
    for (int at = 0; at < (int)FF_ARRAY_ELEMS(OLDER); at++)
        if (OLDER[at] == id) return YP_OLDER + at;
    return YP_OTHER;
}

int yp_codec_of(int32_t kind) {
    if (kind >= YP_H264 && kind <= YP_VP9) return NEWER[kind];
    int32_t at = kind - YP_OLDER;
    return at >= 0 && at < (int32_t)FF_ARRAY_ELEMS(OLDER) ? OLDER[at] : AV_CODEC_ID_NONE;
}

static const char *filter_for(enum AVCodecID id) {
    if (id == AV_CODEC_ID_MPEG4) return "mpeg4_unpack_bframes";
    if (id == AV_CODEC_ID_H264) return "h264_mp4toannexb";
    if (id == AV_CODEC_ID_HEVC) return "hevc_mp4toannexb";
    return NULL;
}

static int32_t depth_of(const AVCodecParameters *has, const AVPixFmtDescriptor *about) {
    if (about) return about->comp[0].depth;
    return has->bits_per_raw_sample > 0 ? has->bits_per_raw_sample : 8;
}

static void shown_size(const AVCodecParameters *has, AVRational shape, yp_shape *out) {
    out->shown_width = has->width;
    out->shown_height = has->height;
    if (shape.num <= 0 || shape.den <= 0) return;
    double ratio = av_q2d(shape);
    if (ratio > 1) out->shown_width = (int32_t)lrint(FFMIN(has->width * ratio, 32768));
    if (ratio < 1) out->shown_height = (int32_t)lrint(FFMIN(has->height / ratio, 32768));
}

int yp_shape_of(yv_media *media, int index, yp_shape *out) {
    memset(out, 0, sizeof(*out));
    if (index < 0 || index >= (int)media->format->nb_streams) return YV_FAIL;
    AVStream *stream = media->format->streams[index];
    const AVCodecParameters *has = stream->codecpar;
    const AVPixFmtDescriptor *about = av_pix_fmt_desc_get(has->format);
    AVRational rate = stream->avg_frame_rate.num ? stream->avg_frame_rate : stream->r_frame_rate;
    out->kind = kind_of(has->codec_id);
    out->width = has->width;
    out->height = has->height;
    out->depth = depth_of(has, about);
    out->subsampled = !about || (about->log2_chroma_w == 1 && about->log2_chroma_h == 1);
    out->dolby_only = dolby_only(has);
    out->bt2020 = has->color_primaries == AVCOL_PRI_BT2020 || has->color_space == AVCOL_SPC_BT2020_NCL;
    out->transfer = has->color_trc == AVCOL_TRC_SMPTE2084 ? 1 : has->color_trc == AVCOL_TRC_ARIB_STD_B67 ? 2 : 0;
    out->full_range = has->color_range == AVCOL_RANGE_JPEG;
    out->tag = has->codec_tag;
    out->rate = rate.num && rate.den ? av_q2d(rate) : 0;
    shown_size(has, av_guess_sample_aspect_ratio(media->format, stream, NULL), out);
    return YV_OK;
}

int yp_name(const yv_media *media, char *out, int room) {
    const AVDictionaryEntry *tag = av_dict_get(media->format->metadata, "title", NULL, 0);
    if (!tag || room <= 0) return YV_FAIL;
    av_strlcpy(out, tag->value, room);
    return YV_OK;
}

int yp_feed_new(yp_feed **out, const yv_media *media, int index, char *why, int room) {
    *out = NULL;
    if (index < 0 || index >= (int)media->format->nb_streams) return say("no such track", why, room);
    const AVStream *stream = media->format->streams[index];
    const char *name = filter_for(stream->codecpar->codec_id);
    const AVBitStreamFilter *filter = name ? av_bsf_get_by_name(name) : NULL;
    if (name && !filter) return say("this FFmpeg has no filter for this format", why, room);
    yp_feed *feed = av_mallocz(sizeof(*feed));
    if (!feed) return say("out of memory", why, room);
    feed->held = av_packet_alloc();
    int code = feed->held ? 0 : AVERROR(ENOMEM);
    if (code >= 0) code = filter ? av_bsf_alloc(filter, &feed->filter) : av_bsf_get_null_filter(&feed->filter);
    if (code >= 0) code = avcodec_parameters_copy(feed->filter->par_in, stream->codecpar);
    if (code >= 0) {
        feed->filter->time_base_in = stream->time_base;
        code = av_bsf_init(feed->filter);
    }
    if (code < 0) {
        yp_feed_free(feed);
        return explain(code, why, room);
    }
    int64_t start = media->format->start_time;
    feed->start = start == AV_NOPTS_VALUE ? 0 : start / (double)AV_TIME_BASE;
    *out = feed;
    return YV_OK;
}

void yp_feed_free(yp_feed *feed) {
    if (!feed) return;
    av_packet_free(&feed->held);
    av_bsf_free(&feed->filter);
    av_free(feed);
}

void yp_feed_flush(yp_feed *feed) {
    av_packet_unref(feed->held);
    av_bsf_flush(feed->filter);
    feed->last = 0;
}

void yp_feed_setup(const yp_feed *feed, const uint8_t **bytes, int32_t *size) {
    *bytes = feed->filter->par_out->extradata;
    *size = *bytes ? feed->filter->par_out->extradata_size : 0;
}

int yp_feed_send(yp_feed *feed, yv_packet *packet) {
    int code = av_bsf_send_packet(feed->filter, packet);
    if (code == AVERROR(EAGAIN)) return YV_WAIT;
    return code < 0 ? YV_FAIL : YV_OK;
}

int yp_feed_next(yp_feed *feed, yp_piece *out) {
    memset(out, 0, sizeof(*out));
    av_packet_unref(feed->held);
    int code = av_bsf_receive_packet(feed->filter, feed->held);
    if (code == AVERROR(EAGAIN)) return YV_WAIT;
    if (code == AVERROR_EOF) return YV_END;
    if (code < 0) return YV_FAIL;
    int64_t at = feed->held->pts != AV_NOPTS_VALUE ? feed->held->pts : feed->held->dts;
    if (at != AV_NOPTS_VALUE) feed->last = at * av_q2d(feed->filter->time_base_out) - feed->start;
    out->at = feed->last;
    out->bytes = feed->held->data;
    out->size = feed->held->size;
    out->stamped = feed->held->pts != AV_NOPTS_VALUE;
    out->key = !!(feed->held->flags & AV_PKT_FLAG_KEY);
    return YV_OK;
}
