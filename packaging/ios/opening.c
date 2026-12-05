// The official opening uses WMAv2 in ASF. Decode only its audio stream.
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libavutil/mem.h>
#include <libavutil/intreadwrite.h>
#include <math.h>
#include <stdint.h>
#include <string.h>

#define AUDIO_LIMIT (256u * 1024u * 1024u)

static int receive_audio(AVCodecContext *decoder, AVFrame *frame, AVIOContext *out,
                         int *channels, int *rate) {
    int status;
    while ((status = avcodec_receive_frame(decoder, frame)) >= 0) {
        int n = frame->ch_layout.nb_channels;
        if (frame->format != AV_SAMPLE_FMT_FLTP || n < 1 || n > 2 ||
            frame->sample_rate <= 0 || frame->sample_rate > 192000 ||
            (*channels && (*channels != n || *rate != frame->sample_rate)) ||
            avio_tell(out) + (int64_t)frame->nb_samples * n * 2 > AUDIO_LIMIT)
            return AVERROR_INVALIDDATA;
        *channels = n;
        *rate = frame->sample_rate;
        for (int i = 0; i < frame->nb_samples; ++i) {
            for (int ch = 0; ch < n; ++ch) {
                float sample = ((const float *)frame->extended_data[ch])[i];
                sample = fminf(32767.f, fmaxf(-32768.f, sample * 32768.f));
                avio_wl16(out, (uint16_t)(int16_t)lrintf(sample));
            }
        }
        av_frame_unref(frame);
        if (out->error < 0) return out->error;
    }
    return (status == AVERROR(EAGAIN) || status == AVERROR_EOF) ? 0 : status;
}

// Passing no output checks for a supported, decodable first audio frame.
int clannad_opening_read(const char *path, uint8_t **data, size_t *size) {
    AVFormatContext *format = NULL;
    AVCodecContext *decoder = NULL;
    AVPacket *packet = NULL;
    AVFrame *frame = NULL;
    AVIOContext *out = NULL;
    uint8_t *buffer = NULL;
    int ch = 0, rate = 0, result = -1;
    const AVCodec *codec = NULL;
    if (avformat_open_input(&format, path, NULL, NULL) < 0 ||
        avformat_find_stream_info(format, NULL) < 0) goto done;
    int stream = av_find_best_stream(format, AVMEDIA_TYPE_AUDIO, -1, -1, &codec, 0);
    if (stream < 0 || !codec || codec->id != AV_CODEC_ID_WMAV2) goto done;
    decoder = avcodec_alloc_context3(codec);
    if (!decoder || avcodec_parameters_to_context(decoder, format->streams[stream]->codecpar) < 0 ||
        avcodec_open2(decoder, codec, NULL) < 0 || avio_open_dyn_buf(&out) < 0) goto done;
    packet = av_packet_alloc();
    frame = av_frame_alloc();
    if (!packet || !frame) goto done;
    const uint8_t header[44] = {0};
    avio_write(out, header, sizeof(header));
    int status;
    while ((status = av_read_frame(format, packet)) >= 0) {
        if (packet->stream_index == stream &&
            (avcodec_send_packet(decoder, packet) < 0 ||
             receive_audio(decoder, frame, out, &ch, &rate) < 0)) goto done;
        av_packet_unref(packet);
        if (!data && ch) { result = 0; goto done; }
    }
    if (status != AVERROR_EOF || avcodec_send_packet(decoder, NULL) < 0 ||
        receive_audio(decoder, frame, out, &ch, &rate) < 0 || !ch) goto done;
    int bytes = avio_close_dyn_buf(out, &buffer);
    out = NULL;
    if (bytes <= 44) goto done;
    memcpy(buffer, "RIFF", 4); AV_WL32(buffer + 4, bytes - 8);
    memcpy(buffer + 8, "WAVEfmt ", 8); AV_WL32(buffer + 16, 16);
    AV_WL16(buffer + 20, 1); AV_WL16(buffer + 22, ch);
    AV_WL32(buffer + 24, rate); AV_WL32(buffer + 28, rate * ch * 2);
    AV_WL16(buffer + 32, ch * 2); AV_WL16(buffer + 34, 16);
    memcpy(buffer + 36, "data", 4); AV_WL32(buffer + 40, bytes - 44);
    if (data) { *data = buffer; *size = (size_t)bytes; buffer = NULL; }
    result = 0;
done:
    if (out) avio_close_dyn_buf(out, &buffer);
    av_free(buffer);
    av_frame_free(&frame);
    av_packet_free(&packet);
    avcodec_free_context(&decoder);
    avformat_close_input(&format);
    return result;
}

void clannad_opening_free(uint8_t *data) { av_free(data); }
