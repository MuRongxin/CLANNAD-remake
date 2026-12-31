package org.springhill.clannadremake;

import android.media.AudioAttributes;
import android.os.Bundle;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import java.util.Locale;

/**
 * 内置自发声（{@code AccessibilityMode::SelfVoicing}）的 TTS 引擎。
 *
 * <p><b>严格懒初始化。</b>构造时绝不创建 {@link TextToSpeech}：只有玩家显式切到
 * 「自发声」且 Rust 真的下发了一条播报时，才第一次实例化引擎。
 * {@code ScreenReaderOnly} 与 {@code Auto} 走的是 {@link AccessibilityHost} 的系统通道，
 * 一辈子不会走到这里。
 *
 * <p><b>代际回收是硬要求。</b>每条播报用 {@code Long.toString(generation)} 当
 * {@code utteranceId}，并且<b>任何</b>结束路径（读完、报错、被 {@code QUEUE_FLUSH} 抢占、
 * 被 {@code stop()} 打断、引擎没接下这一条、引擎初始化失败）都必须回调
 * {@code GameActivity.a11ySpeechFinished(generation)}。漏一条就等于永久泄漏 Rust 侧的
 * {@code audio.narrating()} 朗读通道锁：BGM ducking 与 {@code Auto} 翻页会永远卡住。
 *
 * <p>除 {@link UtteranceProgressListener} 的回调（跑在 binder 线程，只做 JNI 入队）之外，
 * 本类的全部状态都只在 UI 线程上改，因此不需要任何锁。
 */
final class AccessibilitySpeech {
    private final GameActivity activity;
    private TextToSpeech engine;
    private boolean initializing;
    /** 引擎初始化失败后的静默降级：此后每条播报都立刻释放通道锁，绝不再拉起引擎。 */
    private boolean failed;
    private boolean released;
    /** 引擎初始化期间的有界队列：主语言 + 紧跟的副语言正好两槽。 */
    private static final int MAX_QUEUED = 2;
    private final Pending[] queued = new Pending[MAX_QUEUED];
    private int queuedCount;

    private static final class Pending {
        final long generation;
        final String text;
        final String lang;
        final float rate;
        final float volume;
        final boolean interrupt;

        Pending(long generation, String text, String lang, float rate, float volume, boolean interrupt) {
            this.generation = generation;
            this.text = text;
            this.lang = lang;
            this.rate = rate;
            this.volume = volume;
            this.interrupt = interrupt;
        }
    }

    AccessibilitySpeech(GameActivity activity) {
        this.activity = activity;
    }

    /** Rust 侧下发一条播报。运行在 Rust 工作线程，统一转到 UI 线程。 */
    void speak(final long generation, final String text, final String lang,
               final float rate, final float volume, final boolean interrupt) {
        activity.runOnUiThread(() -> speakNow(generation, text, lang, rate, volume, interrupt));
    }

    void stop() {
        activity.runOnUiThread(this::stopNow);
    }

    void shutdown() {
        activity.runOnUiThread(this::shutdownNow);
    }

    private void speakNow(long generation, String text, String lang,
                          float rate, float volume, boolean interrupt) {
        if (generation < 0) return;
        // 没有内容、已降级、已销毁：都必须立刻释放这一代，否则 Rust 侧永远等不到结束。
        if (text == null || text.isEmpty() || failed || released) {
            GameActivity.a11ySpeechFinished(generation);
            return;
        }
        Pending request = new Pending(generation, text, lang, rate, volume, interrupt);
        if (initializing) {
            enqueue(request);
            return;
        }
        if (engine == null) {
            initializing = true;
            enqueue(request);
            engine = new TextToSpeech(activity, this::onInit);
            return;
        }
        emit(request);
    }

    /**
     * 引擎还没就绪时的有界排队。
     *
     * <p>打断型播报（正文、状态、面板）把旧队列整条清掉并逐条释放通道锁：玩家要听的是
     * 最新的这一句，旧句子不该再排队。非打断型播报（双语模式紧跟的副语言）追加到队尾，
     * {@code onInit} 之后按序 {@code emit}——单槽实现会把它前面的主语言挤掉，玩家只听到
     * 副语言。队列满了就释放最老的一条：宁可少念一句，也不能让任何一代的通道锁泄漏。
     */
    private void enqueue(Pending request) {
        if (request.interrupt) {
            releaseQueued();
        } else if (queuedCount == MAX_QUEUED) {
            GameActivity.a11ySpeechFinished(queued[0].generation);
            System.arraycopy(queued, 1, queued, 0, MAX_QUEUED - 1);
            queued[queuedCount - 1] = null;
            queuedCount--;
        }
        queued[queuedCount++] = request;
    }

    /** 逐条释放所有待播代际：漏一条就等于永久泄漏 Rust 侧的朗读通道锁。 */
    private void releaseQueued() {
        for (int i = 0; i < queuedCount; i++) {
            GameActivity.a11ySpeechFinished(queued[i].generation);
            queued[i] = null;
        }
        queuedCount = 0;
    }

    private void onInit(int status) {
        initializing = false;
        if (status != TextToSpeech.SUCCESS || engine == null) {
            // 引擎用不了：立刻释放全部待播代际并静默降级，绝不把玩家卡在「朗读还在出声」。
            failed = true;
            releaseQueued();
            shutdownEngine();
            return;
        }
        configure();
        Pending[] snapshot = queued.clone();
        int count = queuedCount;
        for (int i = 0; i < count; i++) queued[i] = null;
        queuedCount = 0;
        for (int i = 0; i < count; i++) emit(snapshot[i]);
    }

    private void configure() {
        engine.setAudioAttributes(new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build());
        engine.setOnUtteranceProgressListener(new UtteranceProgressListener() {
            @Override public void onStart(String utteranceId) {
                // 起播不需要回调：Rust 侧的占用在 speak() 之前就已经记上了。
            }

            @Override public void onDone(String utteranceId) {
                finish(utteranceId);
            }

            @Override public void onError(String utteranceId) {
                finish(utteranceId);
            }

            @Override public void onError(String utteranceId, int error) {
                finish(utteranceId);
            }

            @Override public void onStop(String utteranceId, boolean interrupted) {
                finish(utteranceId);
            }
        });
    }

    private void finish(String utteranceId) {
        if (utteranceId == null) return;
        long generation;
        try {
            generation = Long.parseLong(utteranceId);
        } catch (NumberFormatException unreadable) {
            return;
        }
        if (generation < 0) return;
        GameActivity.a11ySpeechFinished(generation);
    }

    private void emit(Pending request) {
        if (engine == null || released || failed) {
            GameActivity.a11ySpeechFinished(request.generation);
            return;
        }
        if (request.lang != null && !request.lang.isEmpty()) {
            engine.setLanguage(localeOf(request.lang));
        }
        engine.setSpeechRate(rateOf(request.rate));
        Bundle params = new Bundle();
        params.putFloat(TextToSpeech.Engine.KEY_PARAM_VOLUME, volumeOf(request.volume));
        int queue = request.interrupt ? TextToSpeech.QUEUE_FLUSH : TextToSpeech.QUEUE_ADD;
        if (engine.speak(request.text, queue, params, Long.toString(request.generation))
                != TextToSpeech.SUCCESS) {
            // 引擎没接下这一条就不会有任何回调：必须自己释放，否则通道锁永久泄漏。
            GameActivity.a11ySpeechFinished(request.generation);
        }
    }

    private void stopNow() {
        releaseQueued();
        // 在途播报由 UtteranceProgressListener.onStop 回收，这里不用自己补回调。
        if (engine != null && !initializing) engine.stop();
    }

    private void shutdownNow() {
        released = true;
        releaseQueued();
        shutdownEngine();
    }

    private void shutdownEngine() {
        TextToSpeech current = engine;
        engine = null;
        initializing = false;
        if (current == null) return;
        try {
            current.stop();
        } catch (RuntimeException ignored) {
            // 引擎已经断开：shutdown 仍然要跑，资源必须释放。
        }
        current.shutdown();
    }

    /** BCP-47 → 引擎语言。中文与日文必须精确落到各自语种，否则会用中文音读日文。 */
    static Locale localeOf(String tag) {
        if (tag == null) return Locale.getDefault();
        String lower = tag.toLowerCase(Locale.ROOT);
        if (lower.startsWith("ja")) return Locale.JAPANESE;
        if (lower.startsWith("zh")) return Locale.SIMPLIFIED_CHINESE;
        try {
            Locale parsed = Locale.forLanguageTag(tag);
            return parsed.getLanguage().isEmpty() ? Locale.getDefault() : parsed;
        } catch (RuntimeException unreadable) {
            return Locale.getDefault();
        }
    }

    private static float rateOf(float rate) {
        if (Float.isNaN(rate) || Float.isInfinite(rate) || rate <= 0f) return 1f;
        return Math.min(rate, 4f);
    }

    private static float volumeOf(float volume) {
        if (Float.isNaN(volume) || volume < 0f) return 0f;
        return Math.min(volume, 1f);
    }
}
