#define COBJMACROS
#include "av.h"

#include <stdio.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avstring.h>
#include <libavutil/channel_layout.h>
#include <libavutil/dovi_meta.h>
#include <libavutil/hwcontext.h>
#if defined(_WIN32) && !defined(YORU_CROSS)
#define SHARED_PICTURES
#include <libavutil/hwcontext_d3d11va.h>
#endif
#include <libavutil/mastering_display_metadata.h>
#include <libavutil/pixdesc.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#if defined(_WIN32)
#define HARD_FORMAT AV_PIX_FMT_D3D11
#define HARD_DEVICE AV_HWDEVICE_TYPE_D3D11VA
#elif defined(__APPLE__)
#define HARD_FORMAT AV_PIX_FMT_VIDEOTOOLBOX
#define HARD_DEVICE AV_HWDEVICE_TYPE_VIDEOTOOLBOX
#elif defined(__ANDROID__)
#define HARD_FORMAT AV_PIX_FMT_MEDIACODEC
#define HARD_DEVICE AV_HWDEVICE_TYPE_MEDIACODEC
#else
#define HARD_FORMAT AV_PIX_FMT_VAAPI
#define HARD_DEVICE AV_HWDEVICE_TYPE_VAAPI
#define FIRST_NODE 128
#define MOST_NODES 4
#endif

#define MOST_FAILURES 8
#define EXTRA_SURFACES 8
#define KEPT 48
#define LAST_SECOND 1e9
#define KEY_BYTES (96 << 20)
#define KEY_LATER 500000
#define TITLE_PIXELS (4096 * 4096)
#define TITLE_BYTES (16 << 20)
#define MOST_CHANNELS 32
#define FRONT 0.369
#define REAR 0.262

struct yv_media {
    AVFormatContext *format;
    volatile int32_t *stop;
};

struct yv_decoder {
    AVCodecContext *codec;
    AVRational base;
    AVRational shape;
    double lasts;
    int64_t offset;
    struct SwsContext *convert;
    int32_t hard_only;
    int32_t on_chip;
    int32_t wants_key;
    int32_t proven;
    int32_t failures;
    AVPacket *kept[KEPT];
    int kept_count;
    int kept_sent;
    int32_t dolby_only;
    int32_t transfer;
    int32_t primaries;
    int32_t matrix;
};

struct yv_sound {
    SwrContext *mix;
    AVChannelLayout from;
    int from_rate;
    int from_format;
    int rate;
    int wide;
};

struct yv_titles {
    AVCodecContext *codec;
    AVRational base;
    int64_t start;
    int width;
    int height;
    AVSubtitle shown;
    int held;
};

static int explain(int code, char *why, int room) {
    if (why && room > 0) av_strerror(code, why, room);
    return YV_FAIL;
}

static int say(const char *text, char *why, int room) {
    if (why && room > 0) av_strlcpy(why, text, room);
    return YV_FAIL;
}

static int stopped(void *opaque) {
    const yv_media *media = opaque;
    return *media->stop != 0;
}

int yv_versions(int32_t *codec, int32_t *format, int32_t *util) {
    *codec = avcodec_version() >> 16;
    *format = avformat_version() >> 16;
    *util = avutil_version() >> 16;
    return *codec == LIBAVCODEC_VERSION_MAJOR && *format == LIBAVFORMAT_VERSION_MAJOR && *util == LIBAVUTIL_VERSION_MAJOR;
}

int yv_open(yv_media **out, const char *url, const char *headers, volatile int32_t *stop, char *why, int room) {
    *out = NULL;
    av_log_set_level(AV_LOG_ERROR);
    yv_media *media = av_mallocz(sizeof(*media));
    if (!media) return say("out of memory", why, room);
    media->stop = stop;
    media->format = avformat_alloc_context();
    if (!media->format) {
        av_free(media);
        return say("out of memory", why, room);
    }
    media->format->interrupt_callback.callback = stopped;
    media->format->interrupt_callback.opaque = media;
    AVDictionary *options = NULL;
    if (headers && *headers) av_dict_set(&options, "headers", headers, 0);
    if (!av_strncasecmp(url, "http", 4)) {
        av_dict_set(&options, "reconnect", "1", 0);
        av_dict_set(&options, "reconnect_delay_max", "1", 0);
    }
    int code = avformat_open_input(&media->format, url, NULL, &options);
    av_dict_free(&options);
    if (code < 0) {
        av_free(media);
        return explain(code, why, room);
    }
    code = avformat_find_stream_info(media->format, NULL);
    if (code < 0) {
        yv_close(media);
        return explain(code, why, room);
    }
    for (unsigned at = 0; at < media->format->nb_streams; at++) media->format->streams[at]->discard = AVDISCARD_ALL;
    *out = media;
    return YV_OK;
}

void yv_close(yv_media *media) {
    if (!media) return;
    avformat_close_input(&media->format);
    av_free(media);
}

double yv_length(const yv_media *media) {
    return media->format->duration > 0 ? media->format->duration / (double)AV_TIME_BASE : 0;
}

int yv_streams(const yv_media *media) {
    return media->format->nb_streams;
}

int yv_describe(const yv_media *media, int index, yv_stream *out) {
    memset(out, 0, sizeof(*out));
    if (index < 0 || index >= (int)media->format->nb_streams) return YV_FAIL;
    const AVStream *stream = media->format->streams[index];
    const AVCodecParameters *has = stream->codecpar;
    out->kind = 0;
    if (has->codec_type == AVMEDIA_TYPE_VIDEO && !(stream->disposition & AV_DISPOSITION_ATTACHED_PIC)) out->kind = 1;
    if (has->codec_type == AVMEDIA_TYPE_AUDIO) out->kind = 2;
    if (has->codec_type == AVMEDIA_TYPE_SUBTITLE) out->kind = 3;
    out->width = has->width;
    out->height = has->height;
    out->channels = has->ch_layout.nb_channels;
    out->chosen = !!(stream->disposition & AV_DISPOSITION_DEFAULT);
    out->forced = !!(stream->disposition & AV_DISPOSITION_FORCED);
    AVRational rate = stream->avg_frame_rate.num ? stream->avg_frame_rate : stream->r_frame_rate;
    out->rate = rate.num && rate.den ? av_q2d(rate) : 0;
    av_strlcpy(out->codec, avcodec_get_name(has->codec_id), sizeof(out->codec));
    const AVDictionaryEntry *tag = av_dict_get(stream->metadata, "language", NULL, 0);
    if (tag) av_strlcpy(out->language, tag->value, sizeof(out->language));
    tag = av_dict_get(stream->metadata, "title", NULL, 0);
    if (tag) av_strlcpy(out->title, tag->value, sizeof(out->title));
    return YV_OK;
}

static double tagged_seconds(const AVDictionary *tags) {
    const AVDictionaryEntry *tag = NULL;
    const char *first = NULL;
    double found = 0;
    while ((tag = av_dict_iterate(tags, tag))) {
        int hours, minutes;
        double seconds;
        if (av_strncasecmp(tag->key, "DURATION", 8) || (first && strcmp(tag->key, first) >= 0)) continue;
        if (sscanf(tag->value, "%d:%d:%lf", &hours, &minutes, &seconds) != 3) continue;
        first = tag->key;
        found = hours * 3600.0 + minutes * 60.0 + seconds;
    }
    return found;
}

int yv_facts_of(const yv_media *media, int index, yv_facts *out) {
    memset(out, 0, sizeof(*out));
    if (index < 0 || index >= (int)media->format->nb_streams) return YV_FAIL;
    AVStream *stream = media->format->streams[index];
    int known = stream->duration != AV_NOPTS_VALUE && stream->duration > 0;
    out->seconds = known ? stream->duration * av_q2d(stream->time_base) : tagged_seconds(stream->metadata);
    AVRational shape = av_guess_sample_aspect_ratio(media->format, stream, NULL);
    out->shape = shape.num > 0 && shape.den > 0 ? av_q2d(shape) : 0;
    enum AVColorTransferCharacteristic transfer = stream->codecpar->color_trc;
    const char *name = transfer == AVCOL_TRC_UNSPECIFIED ? NULL : av_color_transfer_name(transfer);
    if (name) av_strlcpy(out->transfer, name, sizeof(out->transfer));
    return YV_OK;
}

int yv_chapters(const yv_media *media) {
    return (int)FFMIN(media->format->nb_chapters, INT32_MAX);
}

int yv_chapter_at(const yv_media *media, int index, yv_chapter *out) {
    memset(out, 0, sizeof(*out));
    if (index < 0 || index >= yv_chapters(media)) return YV_FAIL;
    const AVChapter *chapter = media->format->chapters[index];
    double up = chapter->time_base.num, down = FFMAX(chapter->time_base.den, 1);
    out->start = chapter->start == AV_NOPTS_VALUE ? -1 : chapter->start * up / down;
    out->end = chapter->end == AV_NOPTS_VALUE ? -1 : chapter->end * up / down;
    const AVDictionaryEntry *tag = av_dict_get(chapter->metadata, "title", NULL, 0);
    if (tag) av_strlcpy(out->title, tag->value, sizeof(out->title));
    return YV_OK;
}

void yv_use(yv_media *media, int index, int wanted) {
    if (index < 0 || index >= (int)media->format->nb_streams) return;
    media->format->streams[index]->discard = wanted ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
}

int yv_read(yv_media *media, yv_packet **out, int *stream, char *why, int room) {
    *out = NULL;
    AVPacket *packet = av_packet_alloc();
    if (!packet) return say("out of memory", why, room);
    int code = av_read_frame(media->format, packet);
    while (code >= 0 && (media->format->streams[packet->stream_index]->discard >= AVDISCARD_ALL ||
                         (packet->size <= 0 && !packet->side_data_elems))) {
        av_packet_unref(packet);
        code = av_read_frame(media->format, packet);
    }
    if (code < 0) {
        av_packet_free(&packet);
        if (code == AVERROR_EOF) return YV_END;
        if (code == AVERROR_EXIT || code == AVERROR(EAGAIN)) return YV_WAIT;
        return explain(code, why, room);
    }
    *stream = packet->stream_index;
    *out = packet;
    return YV_OK;
}

static int stream_only(const AVFormatContext *format) {
    return !strcmp(format->iformat->name, "mpegts") || !strcmp(format->iformat->name, "mpeg");
}

static int wanted_video(const AVFormatContext *format) {
    for (unsigned at = 0; at < format->nb_streams; at++) {
        const AVStream *stream = format->streams[at];
        if (stream->codecpar->codec_type == AVMEDIA_TYPE_VIDEO && stream->discard < AVDISCARD_ALL) return (int)at;
    }
    return -1;
}

static int64_t last_key(AVFormatContext *format, int video, int64_t until, int *code) {
    AVPacket *packet = av_packet_alloc();
    int64_t place = -1, read = 0;
    if (!packet) return -1;
    while (read < KEY_BYTES && (*code = av_read_frame(format, packet)) >= 0) {
        int64_t at = packet->pts != AV_NOPTS_VALUE ? packet->pts : packet->dts;
        int ours = packet->stream_index == video && at != AV_NOPTS_VALUE;
        if (ours) at = av_rescale_q(at, format->streams[video]->time_base, AV_TIME_BASE_Q);
        int key = ours && (packet->flags & AV_PKT_FLAG_KEY);
        if (key && at <= until && packet->pos >= 0) place = packet->pos;
        read += packet->size;
        av_packet_unref(packet);
        if (ours && at > until + KEY_LATER) break;
    }
    av_packet_free(&packet);
    return place;
}

static int seek_key(AVFormatContext *format, int video, int64_t start, int64_t at) {
    static const int64_t back[] = {2, 6, 15, 40};
    if (at <= start) return avformat_seek_file(format, -1, INT64_MIN, 0, 0, AVSEEK_FLAG_BYTE);
    for (unsigned turn = 0; turn < sizeof(back) / sizeof(*back); turn++) {
        int64_t from = FFMAX(start, at - back[turn] * AV_TIME_BASE);
        int first = from == start;
        int code = avformat_seek_file(format, -1, INT64_MIN, first ? 0 : from, first ? 0 : from,
                                      first ? AVSEEK_FLAG_BYTE : 0);
        if (code < 0) return code;
        int64_t place = last_key(format, video, at, &code);
        if (code == AVERROR_EXIT) return code;
        if (place >= 0) return avformat_seek_file(format, -1, INT64_MIN, place, place, AVSEEK_FLAG_BYTE);
        if (first) break;
    }
    return avformat_seek_file(format, -1, INT64_MIN, at, at, 0);
}

int yv_seek(yv_media *media, double seconds, char *why, int room) {
    int64_t start = media->format->start_time == AV_NOPTS_VALUE ? 0 : media->format->start_time;
    int64_t at = start + (int64_t)(av_clipd(seconds, 0, LAST_SECOND) * AV_TIME_BASE);
    if (media->format->pb) {
        media->format->pb->error = 0;
        media->format->pb->eof_reached = 0;
    }
    int video = stream_only(media->format) ? wanted_video(media->format) : -1;
    int code = video >= 0 ? seek_key(media->format, video, start, at)
                          : avformat_seek_file(media->format, -1, INT64_MIN, at, at, 0);
    if (code < 0 && code != AVERROR_EXIT) code = avformat_seek_file(media->format, -1, INT64_MIN, at, INT64_MAX, 0);
    if (code == AVERROR_EXIT) return YV_WAIT;
    return code < 0 ? explain(code, why, room) : YV_OK;
}

double yv_packet_at(const yv_media *media, const yv_packet *packet) {
    int64_t at = packet->dts != AV_NOPTS_VALUE ? packet->dts : packet->pts;
    if (at == AV_NOPTS_VALUE) return -1;
    int64_t start = media->format->start_time == AV_NOPTS_VALUE ? 0 : media->format->start_time;
    return at * av_q2d(media->format->streams[packet->stream_index]->time_base) - start / (double)AV_TIME_BASE;
}

double yv_packet_lasts(const yv_media *media, const yv_packet *packet) {
    return packet->duration > 0 ? packet->duration * av_q2d(media->format->streams[packet->stream_index]->time_base) : 0;
}

int yv_packet_size(const yv_packet *packet) {
    return packet->size;
}

int yv_packet_key(const yv_packet *packet) {
    return (packet->flags & AV_PKT_FLAG_KEY) != 0;
}

void yv_packet_free(yv_packet *packet) {
    av_packet_free(&packet);
}

static enum AVPixelFormat pick_format(AVCodecContext *codec, const enum AVPixelFormat *formats) {
    if (codec->hw_device_ctx) {
        for (const enum AVPixelFormat *format = formats; *format != AV_PIX_FMT_NONE; format++)
            if (*format == HARD_FORMAT) return *format;
    }
    for (const enum AVPixelFormat *format = formats; *format != AV_PIX_FMT_NONE; format++) {
        const AVPixFmtDescriptor *about = av_pix_fmt_desc_get(*format);
        if (about && !(about->flags & AV_PIX_FMT_FLAG_HWACCEL)) return *format;
    }
    return AV_PIX_FMT_NONE;
}

static AVBufferRef *share_device(void *device) {
#ifdef SHARED_PICTURES
    AVBufferRef *ref = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D11VA);
    if (!ref) return NULL;
    AVD3D11VADeviceContext *inner = ((AVHWDeviceContext *)ref->data)->hwctx;
    inner->device = device;
    ID3D11Device_AddRef(inner->device);
    if (av_hwdevice_ctx_init(ref) < 0) av_buffer_unref(&ref);
    return ref;
#else
    (void)device;
    AVBufferRef *ref = NULL;
    if (av_hwdevice_ctx_create(&ref, HARD_DEVICE, NULL, NULL, 0) >= 0) return ref;
#if defined(__linux__) && !defined(__ANDROID__)
    for (int node = FIRST_NODE; node < FIRST_NODE + MOST_NODES; node++) {
        char name[32];
        snprintf(name, sizeof name, "/dev/dri/renderD%d", node);
        if (av_hwdevice_ctx_create(&ref, HARD_DEVICE, name, NULL, 0) >= 0) return ref;
    }
#endif
    return NULL;
#endif
}

static int32_t dolby_only(const AVCodecParameters *has) {
    const AVPacketSideData *side =
        av_packet_side_data_get(has->coded_side_data, has->nb_coded_side_data, AV_PKT_DATA_DOVI_CONF);
    if (!side || side->size < sizeof(AVDOVIDecoderConfigurationRecord)) return 0;
    const AVDOVIDecoderConfigurationRecord *about = (const void *)side->data;
    int lone = about->dv_profile == 5 || (about->dv_profile >= 10 && !about->dv_bl_signal_compatibility_id);
    return lone ? about->dv_profile : 0;
}

#ifdef __ANDROID__
static const AVCodec *chip_for(const AVCodecParameters *has) {
    if (has->codec_type != AVMEDIA_TYPE_VIDEO) return NULL;
    int even = has->format == AV_PIX_FMT_YUV420P || has->format == AV_PIX_FMT_YUV420P10LE;
    if (!even) return NULL;
    switch (has->codec_id) {
    case AV_CODEC_ID_H264:
        return has->format == AV_PIX_FMT_YUV420P ? avcodec_find_decoder_by_name("h264_mediacodec") : NULL;
    case AV_CODEC_ID_HEVC: return avcodec_find_decoder_by_name("hevc_mediacodec");
    case AV_CODEC_ID_VP9: return avcodec_find_decoder_by_name("vp9_mediacodec");
    case AV_CODEC_ID_AV1: return avcodec_find_decoder_by_name("av1_mediacodec");
    default: return NULL;
    }
}
#endif

static int open_codec(yv_decoder *decoder, const AVStream *stream, const AVCodec *codec, void *device) {
    decoder->codec = avcodec_alloc_context3(codec);
    if (!decoder->codec) return AVERROR(ENOMEM);
    int code = avcodec_parameters_to_context(decoder->codec, stream->codecpar);
    if (code < 0) return code;
    decoder->codec->pkt_timebase = stream->time_base;
    decoder->codec->get_format = pick_format;
    decoder->codec->thread_count = stream->codecpar->codec_type == AVMEDIA_TYPE_AUDIO ? 1 : 0;
    if (device && stream->codecpar->codec_type == AVMEDIA_TYPE_VIDEO) {
        decoder->codec->hw_device_ctx = share_device(device);
        decoder->codec->extra_hw_frames = EXTRA_SURFACES;
        decoder->hard_only = stream->codecpar->codec_id == AV_CODEC_ID_AV1;
    }
    return avcodec_open2(decoder->codec, codec, NULL);
}

int yv_decoder_new(yv_decoder **out, yv_media *media, int index, void *device, char *why, int room) {
    *out = NULL;
    if (index < 0 || index >= (int)media->format->nb_streams) return say("no such track", why, room);
    const AVStream *stream = media->format->streams[index];
    yv_decoder *decoder = av_mallocz(sizeof(*decoder));
    if (!decoder) return say("out of memory", why, room);
    int code = AVERROR_DECODER_NOT_FOUND;
#ifdef __ANDROID__
    const AVCodec *chip = device ? chip_for(stream->codecpar) : NULL;
    if (chip) code = open_codec(decoder, stream, chip, NULL);
    decoder->on_chip = chip && code >= 0;
    if (!decoder->on_chip) avcodec_free_context(&decoder->codec);
    device = NULL;
#endif
    if (code < 0) {
        const AVCodec *codec = NULL;
        if (stream->codecpar->codec_id == AV_CODEC_ID_AV1 && device) codec = avcodec_find_decoder_by_name("av1");
        if (!codec) codec = avcodec_find_decoder(stream->codecpar->codec_id);
        if (!codec) {
            yv_decoder_free(decoder);
            return say("no decoder for this format", why, room);
        }
        code = open_codec(decoder, stream, codec, device);
    }
    if (code < 0) {
        yv_decoder_free(decoder);
        return explain(code, why, room);
    }
    decoder->base = stream->time_base;
    decoder->shape = stream->sample_aspect_ratio;
    AVRational rate = stream->avg_frame_rate.num ? stream->avg_frame_rate : stream->r_frame_rate;
    decoder->lasts = rate.num && rate.den ? av_q2d(av_inv_q(rate)) : 0;
    int64_t start = media->format->start_time;
    decoder->offset = start == AV_NOPTS_VALUE ? 0 : av_rescale_q(start, AV_TIME_BASE_Q, stream->time_base);
    decoder->dolby_only = dolby_only(stream->codecpar);
    decoder->transfer = stream->codecpar->color_trc;
    decoder->primaries = stream->codecpar->color_primaries;
    decoder->matrix = stream->codecpar->color_space;
    *out = decoder;
    return YV_OK;
}

static void drop_kept(yv_decoder *decoder) {
    for (int at = decoder->kept_sent; at < decoder->kept_count; at++) av_packet_free(&decoder->kept[at]);
    decoder->kept_count = 0;
    decoder->kept_sent = 0;
}

void yv_decoder_free(yv_decoder *decoder) {
    if (!decoder) return;
    drop_kept(decoder);
    avcodec_free_context(&decoder->codec);
    sws_freeContext(decoder->convert);
    av_free(decoder);
}

static int go_soft(yv_decoder *decoder) {
    decoder->hard_only = 0;
    const AVCodec *codec = avcodec_find_decoder(decoder->codec->codec_id);
    AVCodecContext *made = codec ? avcodec_alloc_context3(codec) : NULL;
    AVCodecParameters *has = avcodec_parameters_alloc();
    int fine = made && has && avcodec_parameters_from_context(has, decoder->codec) >= 0 &&
               avcodec_parameters_to_context(made, has) >= 0;
    if (fine) {
        made->pkt_timebase = decoder->codec->pkt_timebase;
        made->get_format = pick_format;
        made->skip_frame = decoder->codec->skip_frame;
        made->thread_count = 0;
        fine = avcodec_open2(made, codec, NULL) >= 0;
    }
    avcodec_parameters_free(&has);
    if (!fine) {
        avcodec_free_context(&made);
        return 0;
    }
    avcodec_free_context(&decoder->codec);
    decoder->codec = made;
    return 1;
}

static int leave_hard(yv_decoder *decoder) {
    if (!decoder->codec->hw_device_ctx || ++decoder->failures < MOST_FAILURES) return 0;
    decoder->failures = 0;
    if (!go_soft(decoder)) return 0;
    decoder->wants_key = 1;
    return 1;
}

static int leave_chip(yv_decoder *decoder) {
    if (!decoder->on_chip) return 0;
    decoder->on_chip = 0;
    int soft = go_soft(decoder);
    if (!soft) drop_kept(decoder);
    decoder->wants_key = soft && !decoder->kept_count;
    return soft;
}

static int send_kept(yv_decoder *decoder) {
    while (!decoder->on_chip && decoder->kept_sent < decoder->kept_count) {
        AVPacket **next = &decoder->kept[decoder->kept_sent];
        if (avcodec_send_packet(decoder->codec, *next) == AVERROR(EAGAIN)) return 0;
        av_packet_free(next);
        decoder->kept_sent++;
    }
    if (!decoder->on_chip) drop_kept(decoder);
    return 1;
}

int yv_send(yv_decoder *decoder, const yv_packet *packet) {
    int blind = decoder->on_chip && !decoder->proven;
    if (blind && decoder->kept_count && (!packet || decoder->kept_count == KEPT)) blind = !leave_chip(decoder);
    if (!send_kept(decoder)) return YV_WAIT;
    if (decoder->wants_key && packet) {
        if (!(packet->flags & AV_PKT_FLAG_KEY)) return YV_OK;
        decoder->wants_key = 0;
    }
    int code = avcodec_send_packet(decoder->codec, packet);
    if (code < 0 && code != AVERROR(EAGAIN) && code != AVERROR_EOF && leave_chip(decoder)) return yv_send(decoder, packet);
    if (code == AVERROR(ENOSYS) && decoder->hard_only && go_soft(decoder)) code = avcodec_send_packet(decoder->codec, packet);
    if (code < 0 && code != AVERROR(EAGAIN) && code != AVERROR_EOF && leave_hard(decoder)) return yv_send(decoder, packet);
    if (code == AVERROR(EAGAIN)) return YV_WAIT;
    if (code == AVERROR_EOF) return YV_END;
    if (blind && decoder->on_chip && code >= 0 && packet && decoder->kept_count < KEPT) {
        AVPacket *kept = av_packet_clone(packet);
        if (kept) decoder->kept[decoder->kept_count++] = kept;
    }
    return code < 0 ? YV_FAIL : YV_OK;
}

int yv_receive(yv_decoder *decoder, yv_frame **out) {
    *out = NULL;
    AVFrame *frame = av_frame_alloc();
    if (!frame) return YV_FAIL;
    int code = avcodec_receive_frame(decoder->codec, frame);
    while (code == AVERROR(EAGAIN) && !decoder->on_chip && decoder->kept_count) {
        send_kept(decoder);
        code = avcodec_receive_frame(decoder->codec, frame);
    }
    if (code >= 0 && !decoder->proven) {
        decoder->proven = 1;
        if (decoder->on_chip) drop_kept(decoder);
    }
    if (code < 0) {
        av_frame_free(&frame);
        if (code == AVERROR(EAGAIN)) return YV_WAIT;
        if (code != AVERROR_EOF && (leave_chip(decoder) || leave_hard(decoder))) return YV_WAIT;
        return code == AVERROR_EOF ? YV_END : YV_FAIL;
    }
    *out = frame;
    return YV_OK;
}

void yv_flush(yv_decoder *decoder) {
    drop_kept(decoder);
    avcodec_flush_buffers(decoder->codec);
}

void yv_hurry(yv_decoder *decoder, int hurries) {
    decoder->codec->skip_frame = hurries ? AVDISCARD_NONREF : AVDISCARD_DEFAULT;
}

double yv_frame_at(const yv_decoder *decoder, const yv_frame *frame) {
    int64_t at = frame->best_effort_timestamp;
    return at == AV_NOPTS_VALUE ? -1 : (at - decoder->offset) * av_q2d(decoder->base);
}

static int plain(enum AVPixelFormat format) {
    const AVPixFmtDescriptor *about = av_pix_fmt_desc_get(format);
    if (!about || about->nb_components < 3 || av_pix_fmt_count_planes(format) != 3) return 0;
    if (about->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_BE | AV_PIX_FMT_FLAG_FLOAT | AV_PIX_FMT_FLAG_HWACCEL)) return 0;
    return about->comp[0].shift == 0 && about->comp[0].depth <= 16;
}

#ifndef SHARED_PICTURES
static AVFrame *brought_home(const AVFrame *frame) {
    AVFrame *made = av_frame_alloc();
    if (!made) return NULL;
    int code = -1;
#ifdef __APPLE__
    code = av_hwframe_map(made, frame, AV_HWFRAME_MAP_READ);
    if (code < 0) av_frame_unref(made);
#endif
    if (code < 0) code = av_hwframe_transfer_data(made, frame, 0);
    if (code >= 0) code = av_frame_copy_props(made, frame);
    if (code < 0) av_frame_free(&made);
    return made;
}
#endif

static AVFrame *made_plain(yv_decoder *decoder, const AVFrame *frame) {
    AVFrame *made = av_frame_alloc();
    if (!made) return NULL;
    made->format = AV_PIX_FMT_YUV444P10LE;
    made->width = frame->width;
    made->height = frame->height;
    if (av_frame_copy_props(made, frame) < 0 || av_frame_get_buffer(made, 0) < 0) {
        av_frame_free(&made);
        return NULL;
    }
    decoder->convert = sws_getCachedContext(decoder->convert, frame->width, frame->height, frame->format, frame->width,
                                            frame->height, made->format, SWS_BICUBIC, NULL, NULL, NULL);
    if (!decoder->convert || sws_scale(decoder->convert, (const uint8_t *const *)frame->data, frame->linesize, 0,
                                       frame->height, made->data, made->linesize) < 0) {
        av_frame_free(&made);
        return NULL;
    }
    const AVPixFmtDescriptor *about = av_pix_fmt_desc_get(frame->format);
    if (about && (about->flags & AV_PIX_FMT_FLAG_RGB)) {
        made->colorspace = AVCOL_SPC_SMPTE170M;
        made->color_range = AVCOL_RANGE_MPEG;
    }
    return made;
}

static int is_hdr(int32_t transfer) {
    return transfer == AVCOL_TRC_SMPTE2084 || transfer == AVCOL_TRC_ARIB_STD_B67;
}

static void look_at_light(const yv_decoder *decoder, const AVFrame *frame, yv_picture *out) {
    if (out->transfer == AVCOL_TRC_UNSPECIFIED && is_hdr(decoder->transfer)) {
        out->transfer = decoder->transfer;
        if (out->primaries == AVCOL_PRI_UNSPECIFIED) out->primaries = decoder->primaries;
        if (out->matrix == AVCOL_SPC_UNSPECIFIED) out->matrix = decoder->matrix;
    }
    out->dolby_only = decoder->dolby_only;
    const AVFrameSideData *side = av_frame_get_side_data(frame, AV_FRAME_DATA_DOVI_METADATA);
    if (side && av_dovi_get_color((const AVDOVIMetadata *)side->data)->signal_color_space == 2 && !out->dolby_only)
        out->dolby_only = 5;
    side = av_frame_get_side_data(frame, AV_FRAME_DATA_CONTENT_LIGHT_LEVEL);
    if (side) {
        const AVContentLightMetadata *light = (const void *)side->data;
        out->brightest = (int32_t)FFMIN(light->MaxCLL, 65535);
        out->average = (int32_t)FFMIN(light->MaxFALL, 65535);
    }
    side = av_frame_get_side_data(frame, AV_FRAME_DATA_MASTERING_DISPLAY_METADATA);
    if (!side) return;
    const AVMasteringDisplayMetadata *master = (const void *)side->data;
    if (!master->has_luminance || !master->max_luminance.den || !master->min_luminance.den) return;
    out->master_peak = av_q2d(master->max_luminance);
    out->master_black = av_q2d(master->min_luminance);
}

int yv_look(yv_decoder *decoder, yv_frame **held, yv_picture *out) {
    memset(out, 0, sizeof(*out));
    AVFrame *frame = *held;
    int ready = frame->format == HARD_FORMAT;
#ifndef SHARED_PICTURES
    if (ready) {
        AVFrame *made = brought_home(frame);
        if (!made) {
            leave_hard(decoder);
            return YV_FAIL;
        }
        av_frame_free(&frame);
        frame = made;
        *held = made;
    }
    ready = frame->format == AV_PIX_FMT_NV12 || frame->format == AV_PIX_FMT_P010LE;
#endif
    if (!ready && !plain(frame->format)) {
        AVFrame *made = made_plain(decoder, frame);
        if (!made) return YV_FAIL;
        av_frame_free(&frame);
        frame = made;
        *held = made;
    }
    enum AVPixelFormat format = frame->format;
#ifdef SHARED_PICTURES
    if (format == AV_PIX_FMT_D3D11) {
        out->texture = frame->data[0];
        out->slice = (int32_t)(intptr_t)frame->data[1];
        format = ((AVHWFramesContext *)frame->hw_frames_ctx->data)->sw_format;
    }
#endif
    const AVPixFmtDescriptor *about = av_pix_fmt_desc_get(format);
    if (!about) return YV_FAIL;
    out->at = yv_frame_at(decoder, frame);
    out->lasts = frame->duration > 0 ? frame->duration * av_q2d(decoder->base) : decoder->lasts;
    out->width = frame->width;
    out->height = frame->height;
    out->left = (int32_t)frame->crop_left;
    out->top = (int32_t)frame->crop_top;
    out->shown_width = frame->width - (int32_t)(frame->crop_left + frame->crop_right);
    out->shown_height = frame->height - (int32_t)(frame->crop_top + frame->crop_bottom);
    AVRational shape = decoder->shape.num ? decoder->shape : frame->sample_aspect_ratio;
    out->shape = shape.num && shape.den ? av_q2d(shape) : 1;
    out->depth = about->comp[0].depth;
    out->chroma_x = about->log2_chroma_w;
    out->chroma_y = about->log2_chroma_h;
    out->matrix = frame->colorspace;
    out->primaries = frame->color_primaries;
    out->transfer = frame->color_trc;
    out->full_range = frame->color_range == AVCOL_RANGE_JPEG;
    out->siting = frame->chroma_location;
    out->interlaced = (frame->flags & AV_FRAME_FLAG_INTERLACED) != 0;
    if (!out->texture) {
        for (int at = 0; at < 3; at++) {
            out->planes[at] = frame->data[at];
            out->strides[at] = frame->linesize[at];
        }
    }
    look_at_light(decoder, frame, out);
    decoder->failures = 0;
    return YV_OK;
}

void yv_frame_free(yv_frame *frame) {
    av_frame_free(&frame);
}

int yv_frame_channels(const yv_frame *frame) {
    return frame->ch_layout.nb_channels;
}

yv_sound *yv_sound_new(int rate) {
    yv_sound *sound = av_mallocz(sizeof(*sound));
    if (sound) {
        sound->rate = rate;
        sound->from_format = AV_SAMPLE_FMT_NONE;
    }
    return sound;
}

void yv_sound_free(yv_sound *sound) {
    if (!sound) return;
    swr_free(&sound->mix);
    av_channel_layout_uninit(&sound->from);
    av_free(sound);
}

void yv_sound_clear(yv_sound *sound) {
    swr_free(&sound->mix);
    sound->from_format = AV_SAMPLE_FMT_NONE;
}

static void share_of(enum AVChannel channel, int back, double out[3]) {
    double rear = REAR * (back ? M_SQRT1_2 : 1.0);
    switch (channel) {
    case AV_CHAN_FRONT_LEFT: out[0] = FRONT; break;
    case AV_CHAN_FRONT_RIGHT: out[1] = FRONT; break;
    case AV_CHAN_FRONT_CENTER: out[0] = out[1] = out[2] = FRONT; break;
    case AV_CHAN_FRONT_LEFT_OF_CENTER: out[0] = FRONT; break;
    case AV_CHAN_FRONT_RIGHT_OF_CENTER: out[1] = FRONT; break;
    case AV_CHAN_BACK_LEFT: out[0] = REAR; break;
    case AV_CHAN_BACK_RIGHT: out[1] = REAR; break;
    case AV_CHAN_SIDE_LEFT: out[0] = rear; break;
    case AV_CHAN_SIDE_RIGHT: out[1] = rear; break;
    case AV_CHAN_BACK_CENTER: out[0] = out[1] = REAR * M_SQRT1_2; break;
    default: break;
    }
}

static int fold(SwrContext *mix, const AVChannelLayout *from) {
    double matrix[3 * MOST_CHANNELS] = {0};
    int count = from->nb_channels;
    if (count == 1) {
        matrix[0] = matrix[1] = 1.0;
        return swr_set_matrix(mix, matrix, 1);
    }
    int back = av_channel_layout_index_from_channel(from, AV_CHAN_BACK_LEFT) >= 0;
    for (int at = 0; at < count; at++) {
        double share[3] = {0};
        share_of(av_channel_layout_channel_from_index(from, at), back, share);
        for (int out = 0; out < 3; out++) matrix[out * count + at] = share[out];
    }
    return swr_set_matrix(mix, matrix, count);
}

static int is_wide(const AVChannelLayout *from) {
    if (from->nb_channels <= 2 || from->nb_channels > MOST_CHANNELS) return 0;
    for (int at = 0; at < from->nb_channels; at++) {
        double share[3] = {0};
        share_of(av_channel_layout_channel_from_index(from, at), 0, share);
        if (share[0] > 0 || share[1] > 0) return 1;
    }
    return 0;
}

static int fit(yv_sound *sound, const AVFrame *frame) {
    if (sound->mix && sound->from_format == frame->format && sound->from_rate == frame->sample_rate &&
        av_channel_layout_compare(&sound->from, &frame->ch_layout) == 0)
        return 0;
    AVChannelLayout from = {0};
    int code = frame->ch_layout.order == AV_CHANNEL_ORDER_UNSPEC
                   ? (av_channel_layout_default(&from, frame->ch_layout.nb_channels), 0)
                   : av_channel_layout_copy(&from, &frame->ch_layout);
    if (code < 0) return code;
    swr_free(&sound->mix);
    AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO, three = AV_CHANNEL_LAYOUT_SURROUND;
    sound->wide = is_wide(&from);
    code = swr_alloc_set_opts2(&sound->mix, sound->wide ? &three : &stereo, AV_SAMPLE_FMT_FLT, sound->rate, &from,
                               frame->format, frame->sample_rate, 0, NULL);
    if (code >= 0 && (sound->wide || from.nb_channels == 1)) code = fold(sound->mix, &from);
    av_channel_layout_uninit(&from);
    if (code >= 0) code = swr_init(sound->mix);
    if (code < 0) {
        swr_free(&sound->mix);
        return code;
    }
    av_channel_layout_uninit(&sound->from);
    code = av_channel_layout_copy(&sound->from, &frame->ch_layout);
    sound->from_format = frame->format;
    sound->from_rate = frame->sample_rate;
    return code;
}

int yv_sound_room(yv_sound *sound, const yv_frame *frame) {
    if (fit(sound, frame) < 0) return YV_FAIL;
    return swr_get_out_samples(sound->mix, frame->nb_samples);
}

int yv_sound_wide(const yv_sound *sound) {
    return sound->wide;
}

int yv_sound_convert(yv_sound *sound, const yv_frame *frame, float *out, int room) {
    uint8_t *to[1] = {(uint8_t *)out};
    int made = swr_convert(sound->mix, to, room, (const uint8_t **)frame->extended_data, frame->nb_samples);
    return made < 0 ? YV_FAIL : made;
}

int yv_attached(const yv_media *media, int index, yv_file *out) {
    memset(out, 0, sizeof(*out));
    if (index < 0 || index >= (int)media->format->nb_streams) return YV_FAIL;
    const AVStream *stream = media->format->streams[index];
    const AVCodecParameters *has = stream->codecpar;
    if (has->codec_type != AVMEDIA_TYPE_ATTACHMENT || !has->extradata || has->extradata_size <= 0) return YV_FAIL;
    const AVDictionaryEntry *tag = av_dict_get(stream->metadata, "filename", NULL, 0);
    out->name = tag ? tag->value : "";
    tag = av_dict_get(stream->metadata, "mimetype", NULL, 0);
    out->type = tag ? tag->value : "";
    out->bytes = has->extradata;
    out->size = has->extradata_size;
    return YV_OK;
}

static void video_size(const AVFormatContext *format, int *width, int *height) {
    for (unsigned at = 0; at < format->nb_streams; at++) {
        const AVStream *stream = format->streams[at];
        if (stream->codecpar->codec_type != AVMEDIA_TYPE_VIDEO) continue;
        if (stream->disposition & AV_DISPOSITION_ATTACHED_PIC) continue;
        *width = stream->codecpar->width;
        *height = stream->codecpar->height;
        return;
    }
}

int yv_titles_new(yv_titles **out, const yv_media *media, int index, char *why, int room) {
    *out = NULL;
    if (index < 0 || index >= (int)media->format->nb_streams) return say("no such track", why, room);
    const AVStream *stream = media->format->streams[index];
    if (stream->codecpar->codec_type != AVMEDIA_TYPE_SUBTITLE) return say("not a subtitle track", why, room);
    const AVCodec *codec = avcodec_find_decoder(stream->codecpar->codec_id);
    if (!codec) return say("no decoder for these subtitles", why, room);
    yv_titles *titles = av_mallocz(sizeof(*titles));
    if (!titles) return say("out of memory", why, room);
    titles->codec = avcodec_alloc_context3(codec);
    if (!titles->codec) {
        yv_titles_free(titles);
        return say("out of memory", why, room);
    }
    int code = avcodec_parameters_to_context(titles->codec, stream->codecpar);
    if (code >= 0) {
        titles->codec->pkt_timebase = stream->time_base;
        titles->codec->max_pixels = TITLE_PIXELS;
        titles->codec->sub_charenc_mode = FF_SUB_CHARENC_MODE_IGNORE;
        code = avcodec_open2(titles->codec, codec, NULL);
    }
    if (code < 0) {
        yv_titles_free(titles);
        return explain(code, why, room);
    }
    titles->base = stream->time_base;
    titles->start = media->format->start_time == AV_NOPTS_VALUE ? 0 : media->format->start_time;
    video_size(media->format, &titles->width, &titles->height);
    *out = titles;
    return YV_OK;
}

static void let_go(yv_titles *titles) {
    if (titles->held) avsubtitle_free(&titles->shown);
    titles->held = 0;
}

void yv_titles_free(yv_titles *titles) {
    if (!titles) return;
    let_go(titles);
    avcodec_free_context(&titles->codec);
    av_free(titles);
}

void yv_titles_flush(yv_titles *titles) {
    let_go(titles);
    avcodec_flush_buffers(titles->codec);
}

static int has_pictures(const yv_titles *titles) {
    const AVCodecDescriptor *about = avcodec_descriptor_get(titles->codec->codec_id);
    return about && (about->props & AV_CODEC_PROP_BITMAP_SUB);
}

void yv_titles_script(const yv_titles *titles, yv_script *out) {
    enum AVCodecID id = titles->codec->codec_id;
    out->header = titles->codec->subtitle_header;
    out->size = out->header ? titles->codec->subtitle_header_size : 0;
    out->own_order = id == AV_CODEC_ID_ASS || id == AV_CODEC_ID_SSA;
    out->pictures = has_pictures(titles);
}

static double lasting(const yv_titles *titles, const AVPacket *packet) {
    double from = titles->shown.start_display_time / 1000.0;
    double to = titles->shown.end_display_time / 1000.0;
    double whole = packet->duration > 0 ? packet->duration * av_q2d(titles->base) : 0;
    double told = titles->shown.end_display_time != UINT32_MAX && to > from ? to - from : -1;
    if (whole <= from) return told;
    return told > 0 && has_pictures(titles) ? FFMIN(told, whole - from) : whole - from;
}

static void canvas(const yv_titles *titles, int32_t *width, int32_t *height) {
    int own = titles->codec->width > 0 && titles->codec->height > 0;
    *width = FFMAX(own ? titles->codec->width : titles->width, 0);
    *height = FFMAX(own ? titles->codec->height : titles->height, 0);
}

int yv_titles_read(yv_titles *titles, const yv_packet *packet, yv_shown *out) {
    memset(out, 0, sizeof(*out));
    let_go(titles);
    if (packet->size <= 0 || packet->size > TITLE_BYTES) return YV_WAIT;
    int got = 0;
    int code = avcodec_decode_subtitle2(titles->codec, &titles->shown, &got, packet);
    if (!got) return code < 0 ? YV_FAIL : YV_WAIT;
    titles->held = 1;
    if (titles->shown.pts == AV_NOPTS_VALUE) return YV_FAIL;
    out->at = ((double)titles->shown.pts - (double)titles->start) / AV_TIME_BASE;
    out->at += titles->shown.start_display_time / 1000.0;
    out->lasts = lasting(titles, packet);
    out->parts = (int32_t)FFMIN(titles->shown.num_rects, INT32_MAX);
    canvas(titles, &out->width, &out->height);
    return YV_OK;
}

static const AVSubtitleRect *rect_at(const yv_titles *titles, int index) {
    if (!titles->held || index < 0 || (unsigned)index >= titles->shown.num_rects) return NULL;
    return titles->shown.rects[index];
}

static int drawable(const AVSubtitleRect *rect) {
    if (rect->type != SUBTITLE_BITMAP || !rect->data[0] || !rect->data[1]) return 0;
    if (rect->w <= 0 || rect->h <= 0 || rect->linesize[0] < rect->w) return 0;
    return (int64_t)rect->w * rect->h <= TITLE_PIXELS;
}

int yv_titles_part(const yv_titles *titles, int index, yv_part *out) {
    memset(out, 0, sizeof(*out));
    const AVSubtitleRect *rect = rect_at(titles, index);
    if (!rect) return YV_FAIL;
    if (rect->ass) {
        out->text = rect->ass;
        return YV_OK;
    }
    if (!drawable(rect)) return YV_FAIL;
    int32_t width, height;
    canvas(titles, &width, &height);
    int64_t right = FFMIN((int64_t)rect->x + rect->w, width);
    int64_t bottom = FFMIN((int64_t)rect->y + rect->h, height);
    out->x = FFMAX(rect->x, 0);
    out->y = FFMAX(rect->y, 0);
    if (right <= out->x || bottom <= out->y) return YV_FAIL;
    out->width = (int32_t)(right - out->x);
    out->height = (int32_t)(bottom - out->y);
    return YV_OK;
}

static uint8_t over(uint32_t color, uint32_t alpha) {
    return (uint8_t)(((color & 255) * alpha + 127) / 255);
}

static void mix_colors(const AVSubtitleRect *rect, uint8_t colors[256][4]) {
    memset(colors, 0, 256 * 4);
    for (int at = 0; at < FFMIN(rect->nb_colors, 256); at++) {
        uint32_t color;
        memcpy(&color, rect->data[1] + at * 4, 4);
        uint32_t alpha = color >> 24;
        colors[at][0] = over(color >> 16, alpha);
        colors[at][1] = over(color >> 8, alpha);
        colors[at][2] = over(color, alpha);
        colors[at][3] = (uint8_t)alpha;
    }
}

int yv_titles_paint(const yv_titles *titles, int index, uint8_t *out, int room) {
    yv_part part;
    if (yv_titles_part(titles, index, &part) != YV_OK || part.text) return YV_FAIL;
    if ((int64_t)part.width * part.height * 4 > room) return YV_FAIL;
    const AVSubtitleRect *rect = rect_at(titles, index);
    uint8_t colors[256][4];
    mix_colors(rect, colors);
    int left = part.x - rect->x, top = part.y - rect->y;
    for (int y = 0; y < part.height; y++) {
        const uint8_t *from = rect->data[0] + (ptrdiff_t)(top + y) * rect->linesize[0] + left;
        for (int x = 0; x < part.width; x++, out += 4) memcpy(out, colors[from[x]], 4);
    }
    return YV_OK;
}
