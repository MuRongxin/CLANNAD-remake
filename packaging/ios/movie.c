// Local video reader for iOS. The app cannot spawn an FFmpeg subprocess.
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libswscale/swscale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    AVFormatContext *format;
    AVCodecContext *decoder;
    AVFrame *frame, *held;
    AVPacket *packet;
    struct SwsContext *scale;
    int stream, width, height, draining;
    int64_t next;
    int last, pending;
} Movie;

void clannad_movie_close(Movie *m) {
    if (!m) return;
    sws_freeContext(m->scale);
    av_packet_free(&m->packet);
    av_frame_free(&m->frame);
    av_frame_free(&m->held);
    avcodec_free_context(&m->decoder);
    avformat_close_input(&m->format);
    free(m);
}

Movie *clannad_movie_open(const char *path, int offset, int width, int height) {
    Movie *m = calloc(1, sizeof(*m));
    const AVCodec *codec = NULL;
    AVDictionary *options = NULL;
    if (!m) return NULL;
    m->width = width;
    m->height = height;
    const AVInputFormat *format = av_find_input_format(offset ? "ogg" : "asf");
    if (!format) goto fail;
    av_dict_set(&options, "protocol_whitelist", "file", 0);
    av_dict_set_int(&options, "skip_initial_bytes", offset, 0);
    int status = avformat_open_input(&m->format, path, format, &options);
    av_dict_free(&options);
    if (status < 0 || avformat_find_stream_info(m->format, NULL) < 0) goto fail;
    m->stream = av_find_best_stream(m->format, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
    if (m->stream < 0 || !codec) goto fail;
    AVCodecParameters *params = m->format->streams[m->stream]->codecpar;
    if (params->width != (offset ? 640 : 1280) || params->height != (offset ? 480 : 960)) goto fail;
    m->decoder = avcodec_alloc_context3(codec);
    m->frame = av_frame_alloc();
    m->held = av_frame_alloc();
    m->packet = av_packet_alloc();
    if (!m->decoder || !m->frame || !m->held || !m->packet ||
        avcodec_parameters_to_context(m->decoder, params) < 0) goto fail;
    m->decoder->max_pixels = 1920 * 1080;
    m->decoder->thread_count = 2;
    if (avcodec_open2(m->decoder, codec, NULL) < 0) goto fail;
    return m;
fail:
    clannad_movie_close(m);
    return NULL;
}

Movie *clannad_tv_ending_open(const char *path, int64_t start, int64_t end) {
    if (!path || start < 0 || end <= start) return NULL;
    Movie *m = calloc(1, sizeof(*m));
    const AVCodec *codec = NULL;
    AVDictionary *options = NULL;
    char *url = NULL;
    if (!m) return NULL;
    m->width = 1920;
    m->height = 1080;
    const AVInputFormat *format = av_find_input_format("mov");
    if (!format) goto fail;
    size_t url_len = strlen(path) + 14;
    url = malloc(url_len);
    if (!url) goto fail;
    snprintf(url, url_len, "subfile:file:%s", path);
    av_dict_set(&options, "protocol_whitelist", "file,subfile", 0);
    av_dict_set_int(&options, "start", start, 0);
    av_dict_set_int(&options, "end", end, 0);
    int status = avformat_open_input(&m->format, url, format, &options);
    av_dict_free(&options);
    free(url);
    url = NULL;
    if (status < 0 || avformat_find_stream_info(m->format, NULL) < 0) goto fail;
    m->stream = av_find_best_stream(m->format, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
    if (m->stream < 0 || !codec) goto fail;
    AVCodecParameters *params = m->format->streams[m->stream]->codecpar;
    if (params->width != 1920 || params->height != 1080) goto fail;
    m->decoder = avcodec_alloc_context3(codec);
    m->frame = av_frame_alloc();
    m->held = av_frame_alloc();
    m->packet = av_packet_alloc();
    if (!m->decoder || !m->frame || !m->held || !m->packet ||
        avcodec_parameters_to_context(m->decoder, params) < 0) goto fail;
    m->decoder->max_pixels = 1920 * 1080;
    m->decoder->thread_count = 2;
    if (avcodec_open2(m->decoder, codec, NULL) < 0) goto fail;
    return m;
fail:
    av_dict_free(&options);
    free(url);
    clannad_movie_close(m);
    return NULL;
}

static int receive(Movie *m) {
    for (;;) {
        int status = avcodec_receive_frame(m->decoder, m->frame);
        if (status != AVERROR(EAGAIN) || m->draining) return status;
        while ((status = av_read_frame(m->format, m->packet)) >= 0) {
            // Empty Theora packets hold the preceding frame.
            if (m->packet->stream_index == m->stream && m->packet->size > 0) break;
            av_packet_unref(m->packet);
        }
        if (status < 0 && status != AVERROR_EOF) return status;
        m->draining = status < 0;
        status = avcodec_send_packet(m->decoder, m->draining ? NULL : m->packet);
        av_packet_unref(m->packet);
        if (status < 0) return status;
    }
}

int clannad_movie_read(Movie *m, int index, unsigned char *output) {
    if (!m || index < 0 || !output) return -1;
    AVStream *s = m->format->streams[m->stream];
    AVRational frame_time = m->width == 1920
        ? (AVRational){1001, 24000}
        : (m->width == 960 ? (AVRational){1001, 30000} : (AVRational){1, 30});
    int64_t start = s->start_time == AV_NOPTS_VALUE ? 0 : s->start_time;
    int seekable = (m->width == 960 || m->width == 1920);
    // The OMV wrapper contains irregular Ogg keyframe flags. Decode its
    // sparse Theora frames forward instead of jumping to an unmarked delta.
    if (index < m->last || (seekable && index > m->last + 60)) {
        int64_t target = start + av_rescale_q(seekable && index > 30 ? index - 30 : 0, frame_time, s->time_base);
        if (av_seek_frame(m->format, m->stream, target, AVSEEK_FLAG_BACKWARD) < 0) return -1;
        avcodec_flush_buffers(m->decoder);
        av_frame_unref(m->held);
        av_frame_unref(m->frame);
        m->pending = m->draining = 0;
        m->next = 0;
    }
    while (m->next <= index || !m->held->data[0]) {
        if (!m->pending) {
            int ret = receive(m);
            if (ret == AVERROR_EOF && m->held->data[0] && index - m->next < 30) break;
            if (ret < 0) return -1;
            m->pending = 1;
        }
        int64_t pts = m->frame->best_effort_timestamp;
        if (pts != AV_NOPTS_VALUE)
            m->next = av_rescale_q(pts - start, s->time_base, frame_time);
        if (m->next > index && m->held->data[0]) break;
        av_frame_unref(m->held);
        av_frame_move_ref(m->held, m->frame);
        m->pending = 0;
        m->next++;
    }
    m->last = index;
    AVFrame *f = m->held;
    if (f->width != m->decoder->width || f->height != m->decoder->height) return -1;
    m->scale = sws_getCachedContext(m->scale, f->width, f->height, f->format,
                                    m->width, m->height, AV_PIX_FMT_RGBA,
                                    SWS_BILINEAR, NULL, NULL, NULL);
    if (!m->scale) return -1;
    uint8_t *data[4] = {output};
    int strides[4] = {m->width * 4};
    int rows = sws_scale(m->scale, (const uint8_t *const *)f->data, f->linesize,
                         0, f->height, data, strides);
    return rows == m->height ? 0 : -1;
}
