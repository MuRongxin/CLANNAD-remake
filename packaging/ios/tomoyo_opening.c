// Convert the original Tomoyo After opening (MPEG-PS: MPEG-1 video + MP2 audio)
// into the MJPEG frame bank and PCM WAV the game plays. The iOS app cannot spawn
// an FFmpeg subprocess, so the same closed pipeline runs in-process.
// The source has exactly 5167 frames at 30 fps; Rust validates the frame count
// and JPEG boundaries after this returns.
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/imgutils.h>
#include <libavutil/mem.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#define FRAME_LIMIT 6000u
#define VIDEO_LIMIT (512u * 1024u * 1024u)
#define AUDIO_LIMIT (512u * 1024u * 1024u)
#define WAV_HEADER 44u

static uint8_t clamp_u8(int value) {
    return (uint8_t)(value < 0 ? 0 : value > 255 ? 255 : value);
}

// MPEG-1 uses BT.601 limited range; MJPEG stores full-range YUVJ. Expanding the
// luma/chroma ranges here avoids pulling libswscale into this small path.
static void range_tables(uint8_t luma[256], uint8_t chroma[256]) {
    for (int i = 0; i < 256; ++i) {
        int y = (i - 16) * 255;
        y = (y + (y >= 0 ? 109 : -109)) / 219;
        int c = (i - 128) * 255;
        c = (c + (c >= 0 ? 112 : -112)) / 224 + 128;
        luma[i] = clamp_u8(y);
        chroma[i] = clamp_u8(c);
    }
}

static void put16(uint8_t *at, unsigned value) {
    at[0] = (uint8_t)value;
    at[1] = (uint8_t)(value >> 8);
}

static void put32(uint8_t *at, uint32_t value) {
    at[0] = (uint8_t)value;
    at[1] = (uint8_t)(value >> 8);
    at[2] = (uint8_t)(value >> 16);
    at[3] = (uint8_t)(value >> 24);
}

static int write_wav_header(FILE *out, uint32_t rate, unsigned channels, uint32_t bytes) {
    uint8_t header[WAV_HEADER];
    memcpy(header, "RIFF", 4);
    put32(header + 4, bytes + 36);
    memcpy(header + 8, "WAVEfmt ", 8);
    put32(header + 16, 16);
    put16(header + 20, 1);
    put16(header + 22, channels);
    put32(header + 24, rate);
    put32(header + 28, rate * channels * 2);
    put16(header + 32, channels * 2);
    put16(header + 34, 16);
    memcpy(header + 36, "data", 4);
    put32(header + 40, bytes);
    return fwrite(header, 1, sizeof(header), out) == sizeof(header) ? 0 : -1;
}

typedef struct {
    FILE *video;
    FILE *wav;
    AVCodecContext *encoder;
    AVFrame *picture;
    uint8_t luma[256];
    uint8_t chroma[256];
    unsigned frames, submitted;
    uint64_t video_bytes;
    uint64_t audio_bytes;
    uint32_t rate;
    unsigned channels;
} Output;

static int write_audio(Output *out, const AVFrame *frame) {
    int channels = frame->ch_layout.nb_channels;
    if (channels < 1 || channels > 2 || frame->sample_rate <= 0 || frame->sample_rate > 192000 ||
        (out->channels && (out->channels != (unsigned)channels || out->rate != (uint32_t)frame->sample_rate)))
        return -1;
    out->channels = (unsigned)channels;
    out->rate = (uint32_t)frame->sample_rate;
    uint64_t bytes = (uint64_t)frame->nb_samples * channels * 2;
    if (out->audio_bytes + bytes > AUDIO_LIMIT || out->audio_bytes + bytes > 0xfffffff0u)
        return -1;
    uint8_t buffer[8192];
    if (bytes > sizeof(buffer)) return -1; // mp2 frames are 4608 bytes at most
    for (int i = 0; i < frame->nb_samples; ++i) {
        for (int ch = 0; ch < channels; ++ch) {
            float sample;
            if (frame->format == AV_SAMPLE_FMT_FLTP)
                sample = ((const float *)frame->extended_data[ch])[i] * 32768.f;
            else if (frame->format == AV_SAMPLE_FMT_S16P)
                sample = ((const int16_t *)frame->extended_data[ch])[i];
            else if (frame->format == AV_SAMPLE_FMT_FLT)
                sample = ((const float *)frame->extended_data[0])[i * channels + ch] * 32768.f;
            else if (frame->format == AV_SAMPLE_FMT_S16)
                sample = ((const int16_t *)frame->extended_data[0])[i * channels + ch];
            else
                return -1;
            sample = sample > 32767.f ? 32767.f : sample < -32768.f ? -32768.f : sample;
            int value = (int)(sample < 0 ? sample - 0.5f : sample + 0.5f);
            put16(buffer + (i * channels + ch) * 2, (uint16_t)(int16_t)value);
        }
    }
    if (fwrite(buffer, 1, (size_t)bytes, out->wav) != (size_t)bytes) return -1;
    out->audio_bytes += bytes;
    return 0;
}

static int write_packet(Output *out, AVPacket *packet) {
    if (packet->size <= 0 || packet->data[0] != 0xff || packet->data[1] != 0xd8 ||
        packet->data[packet->size - 2] != 0xff || packet->data[packet->size - 1] != 0xd9)
        return -1;
    if (out->frames >= FRAME_LIMIT || out->video_bytes + (uint64_t)packet->size > VIDEO_LIMIT)
        return -1;
    if (fwrite(packet->data, 1, (size_t)packet->size, out->video) != (size_t)packet->size)
        return -1;
    out->video_bytes += (uint64_t)packet->size;
    ++out->frames;
    return 0;
}

static int drain_encoder(Output *out, AVPacket *packet) {
    for (;;) {
        int status = avcodec_receive_packet(out->encoder, packet);
        if (status == AVERROR(EAGAIN) || status == AVERROR_EOF) return 0;
        if (status < 0) return status;
        int failed = write_packet(out, packet) < 0;
        av_packet_unref(packet);
        if (failed) return -1;
    }
}

static int encode_frame(Output *out, const AVFrame *frame, AVPacket *packet) {
    if (frame->width != out->encoder->width || frame->height != out->encoder->height)
        return -1;
    if (av_frame_make_writable(out->picture) < 0) return -1;
    const int width = frame->width, height = frame->height;
    for (int y = 0; y < height; ++y) {
        const uint8_t *src = frame->data[0] + y * frame->linesize[0];
        uint8_t *dst = out->picture->data[0] + y * out->picture->linesize[0];
        if (frame->format == AV_PIX_FMT_YUV420P) {
            for (int x = 0; x < width; ++x) dst[x] = out->luma[src[x]];
        } else if (frame->format == AV_PIX_FMT_YUVJ420P) {
            memcpy(dst, src, (size_t)width);
        } else {
            return -1;
        }
    }
    for (int plane = 1; plane <= 2; ++plane) {
        const int w = (width + 1) / 2, h = (height + 1) / 2;
        for (int y = 0; y < h; ++y) {
            const uint8_t *src = frame->data[plane] + y * frame->linesize[plane];
            uint8_t *dst = out->picture->data[plane] + y * out->picture->linesize[plane];
            if (frame->format == AV_PIX_FMT_YUV420P) {
                for (int x = 0; x < w; ++x) dst[x] = out->chroma[src[x]];
            } else {
                memcpy(dst, src, (size_t)w);
            }
        }
    }
    out->picture->pts = out->submitted++;
    out->picture->quality = out->encoder->global_quality;
    out->picture->color_range = AVCOL_RANGE_JPEG;
    out->picture->pict_type = AV_PICTURE_TYPE_NONE;
    if (avcodec_send_frame(out->encoder, out->picture) < 0) return -1;
    return drain_encoder(out, packet);
}

static int receive_video(Output *out, AVCodecContext *decoder, AVFrame *frame, AVPacket *packet) {
    for (;;) {
        int status = avcodec_receive_frame(decoder, frame);
        if (status == AVERROR(EAGAIN) || status == AVERROR_EOF) return 0;
        if (status < 0) return status;
        int failed = encode_frame(out, frame, packet) < 0;
        av_frame_unref(frame);
        if (failed) return -1;
    }
}

static int receive_audio(Output *out, AVCodecContext *decoder, AVFrame *frame) {
    for (;;) {
        int status = avcodec_receive_frame(decoder, frame);
        if (status == AVERROR(EAGAIN) || status == AVERROR_EOF) return 0;
        if (status < 0) return status;
        int failed = write_audio(out, frame) < 0;
        av_frame_unref(frame);
        if (failed) return -1;
    }
}

static int convert(const char *source, const char *video_path, const char *wav_path) {
    AVFormatContext *format = NULL;
    AVCodecContext *video_decoder = NULL, *audio_decoder = NULL;
    AVPacket *packet = NULL;
    AVFrame *video_frame = NULL, *audio_frame = NULL;
    Output out = {0};
    int result = -1;

    if (avformat_open_input(&format, source, NULL, NULL) < 0 ||
        avformat_find_stream_info(format, NULL) < 0)
        goto done;
    const AVCodec *video_codec = NULL, *audio_codec = NULL;
    int video_stream = av_find_best_stream(format, AVMEDIA_TYPE_VIDEO, -1, -1, &video_codec, 0);
    int audio_stream = av_find_best_stream(format, AVMEDIA_TYPE_AUDIO, -1, -1, &audio_codec, 0);
    if (video_stream < 0 || audio_stream < 0 || !video_codec || !audio_codec ||
        (video_codec->id != AV_CODEC_ID_MPEG1VIDEO && video_codec->id != AV_CODEC_ID_MPEG2VIDEO) ||
        audio_codec->id != AV_CODEC_ID_MP2)
        goto done;

    video_decoder = avcodec_alloc_context3(video_codec);
    audio_decoder = avcodec_alloc_context3(audio_codec);
    if (!video_decoder || !audio_decoder ||
        avcodec_parameters_to_context(video_decoder, format->streams[video_stream]->codecpar) < 0 ||
        avcodec_parameters_to_context(audio_decoder, format->streams[audio_stream]->codecpar) < 0)
        goto done;
    video_decoder->thread_count = 2;
    video_decoder->max_pixels = 1920 * 1080;
    if (video_decoder->width != 640 || video_decoder->height != 480 || video_decoder->pix_fmt != AV_PIX_FMT_YUV420P)
        goto done;
    if (avcodec_open2(video_decoder, video_codec, NULL) < 0 ||
        avcodec_open2(audio_decoder, audio_codec, NULL) < 0)
        goto done;

    const AVCodec *encoder_codec = avcodec_find_encoder(AV_CODEC_ID_MJPEG);
    if (!encoder_codec) goto done;
    out.encoder = avcodec_alloc_context3(encoder_codec);
    if (!out.encoder) goto done;
    out.encoder->width = video_decoder->width;
    out.encoder->height = video_decoder->height;
    out.encoder->pix_fmt = AV_PIX_FMT_YUVJ420P;
    out.encoder->time_base = (AVRational){1, 30};
    out.encoder->framerate = (AVRational){30, 1};
    out.encoder->flags |= AV_CODEC_FLAG_QSCALE;
    out.encoder->global_quality = 2 * FF_QP2LAMBDA;
    out.encoder->thread_count = 2;
    if (avcodec_open2(out.encoder, encoder_codec, NULL) < 0) goto done;

    out.picture = av_frame_alloc();
    video_frame = av_frame_alloc();
    audio_frame = av_frame_alloc();
    packet = av_packet_alloc();
    if (!out.picture || !video_frame || !audio_frame || !packet) goto done;
    out.picture->format = out.encoder->pix_fmt;
    out.picture->width = out.encoder->width;
    out.picture->height = out.encoder->height;
    if (av_frame_get_buffer(out.picture, 32) < 0) goto done;
    range_tables(out.luma, out.chroma);

    out.video = fopen(video_path, "wb");
    out.wav = fopen(wav_path, "wb");
    if (!out.video || !out.wav) goto done;
    uint8_t empty_header[WAV_HEADER] = {0};
    if (fwrite(empty_header, 1, sizeof(empty_header), out.wav) != sizeof(empty_header)) goto done;

    int status;
    while ((status = av_read_frame(format, packet)) >= 0) {
        if (packet->stream_index == video_stream) {
            int failed = avcodec_send_packet(video_decoder, packet) < 0 ||
                         receive_video(&out, video_decoder, video_frame, packet) < 0;
            av_packet_unref(packet);
            if (failed) goto done;
        } else if (packet->stream_index == audio_stream) {
            int failed = avcodec_send_packet(audio_decoder, packet) < 0 ||
                         receive_audio(&out, audio_decoder, audio_frame) < 0;
            av_packet_unref(packet);
            if (failed) goto done;
        } else {
            av_packet_unref(packet);
        }
    }
    if (status != AVERROR_EOF) goto done;
    if (avcodec_send_packet(video_decoder, NULL) < 0 ||
        receive_video(&out, video_decoder, video_frame, packet) < 0 ||
        avcodec_send_packet(audio_decoder, NULL) < 0 ||
        receive_audio(&out, audio_decoder, audio_frame) < 0 ||
        avcodec_send_frame(out.encoder, NULL) < 0 || drain_encoder(&out, packet) < 0)
        goto done;
    if (out.frames == 0 || out.channels == 0 || out.audio_bytes == 0 ||
        out.video_bytes > 0xffffffffu) goto done;
    if (fflush(out.video) != 0 || ferror(out.video) || fseek(out.wav, 0, SEEK_SET) != 0 ||
        write_wav_header(out.wav, out.rate, out.channels, (uint32_t)out.audio_bytes) < 0 ||
        fflush(out.wav) != 0 || ferror(out.wav))
        goto done;
    result = 0;

done:
    if (out.video) fclose(out.video), out.video = NULL;
    if (out.wav) fclose(out.wav), out.wav = NULL;
    av_frame_free(&out.picture);
    av_frame_free(&video_frame);
    av_frame_free(&audio_frame);
    av_packet_free(&packet);
    avcodec_free_context(&out.encoder);
    avcodec_free_context(&video_decoder);
    avcodec_free_context(&audio_decoder);
    avformat_close_input(&format);
    if (result != 0) {
        remove(video_path);
        remove(wav_path);
    }
    return result;
}

int clannad_tomoyo_opening_convert(const char *source, const char *video_path, const char *wav_path) {
    if (!source || !video_path || !wav_path) return -1;
    return convert(source, video_path, wav_path);
}
