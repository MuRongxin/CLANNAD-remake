package org.springhill.clannadremake;

import android.app.NativeActivity;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.os.Process;
import android.view.DisplayCutout;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

public final class GameActivity extends NativeActivity {
    static { System.loadLibrary("clannad_remake"); }
    private static native void requestExit();
    private static native void requestBack();
    private static native void setInsets(int left, int top, int right, int bottom);
    static native boolean mountHdPack(long generation, byte[] manifest, boolean activate);
    static native void hdPackResult(String message);
    static native long openHdZip(int descriptor) throws java.io.IOException;
    static native long hdZipEntrySize(long archive, String name) throws java.io.IOException;
    static native byte[] readHdZip(long archive, String name, int limit) throws java.io.IOException;
    static native void closeHdZip(long archive);
    static native void selectOriginalDirectory(String tree, boolean accelerate);
    static native byte[] openingPortrait();
    /** 下屏点击回传。语义指令由 Rust 侧解析并复用手柄/触屏的 Action 通路。 */
    static native void subscreenCommand(String command);
    /**
     * 副屏就绪回报。只有下屏真的画出过一帧才置 true，上屏靠它决定要不要让位。
     * 单屏机上永远收不到 true，所以上屏必须保持原样。
     */
    static native void subscreenReady(boolean ready);
    private final Subscreen subscreen = new Subscreen(this);
    /** Rust 每帧推来的面板快照。 */
    public void updateSubscreen(String panel) { subscreen.update(panel); }
    void subscreenTap(String command) { subscreenCommand(command); }
    /** 上屏要求下屏滚一格历史浮层。参数是「几格」，正数往下。 */
    void nudgeSubscreen(String steps) { subscreen.nudge(steps); }
    void notifySubscreenReady(boolean ready) { subscreenReady(ready); }
    private final OriginalAudio originalAudio = new OriginalAudio(this);
    public String openingAudioTool() { return getApplicationInfo().nativeLibraryDir + "/libclannad_op_audio.so"; }
    public String listOriginalResources(String uri, boolean artwork) throws Exception { return originalAudio.list(uri, artwork); }
    public String originalArtDirectory(String candidate) { return originalAudio.artDirectory(candidate); }
    public void chooseOriginalArtDirectory() { originalAudio.chooseArt(); }
    public void rememberOriginalArtDirectory(String uri) { originalAudio.rememberArt(uri); }
    static native void originalArtPicked(String uri, String error);
    private static final int SAVE_REQUEST = 2174;
    private static native void saveDirectoryPicked(String uri, String error);
    public String listOriginalSaves(String uri) throws Exception { return originalAudio.listSaves(uri); }
    public void chooseOriginalSaves() {
        runOnUiThread(() -> {
            try {
                Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivityForResult(intent, SAVE_REQUEST);
            } catch (RuntimeException error) {
                saveDirectoryPicked("", "无法打开系统文件选择器");
            }
        });
    }
    public int openOriginalResource(String uri) throws java.io.IOException { return originalAudio.open(uri); }
    public void originalAudioStatus(String state, String detail) { originalAudio.status(state,detail); }
    private final HdArtwork hdArtwork = new HdArtwork(this);

    public void chooseHdPacks(boolean supplement) { hdArtwork.choose(supplement); }
    public void restoreHdPacks() { hdArtwork.restore(); }
    public byte[] readHdAsset(long generation, String path, int length) throws java.io.IOException {
        return hdArtwork.read(generation, path, length);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == SAVE_REQUEST) {
            android.net.Uri uri = result == RESULT_OK && data != null ? data.getData() : null;
            saveDirectoryPicked(uri == null ? "" : uri.toString(), "");
        }
        if (request == OriginalAudio.ART_REQUEST) originalAudio.artResult(result, data);
        if (request == OriginalAudio.REQUEST) originalAudio.result(result,data);
        if (request == HdArtwork.REQUEST) hdArtwork.result(result, data);
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Window window = getWindow();
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams params = window.getAttributes();
            params.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            window.setAttributes(params);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
        } else {
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
        window.setNavigationBarColor(Color.TRANSPARENT);
        if (Build.VERSION.SDK_INT >= 29) window.setNavigationBarContrastEnforced(false);
        window.getDecorView().addOnLayoutChangeListener((view, left, top, right, bottom,
                oldLeft, oldTop, oldRight, oldBottom) -> {
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                view.post(originalAudio::resize);
            }
        });
        window.getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            int left, top, right, bottom;
            if (Build.VERSION.SDK_INT >= 30) {
                Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                left = bars.left; top = bars.top; right = bars.right; bottom = bars.bottom;
            } else {
                left = insets.getSystemWindowInsetLeft(); top = insets.getSystemWindowInsetTop();
                right = insets.getSystemWindowInsetRight(); bottom = insets.getSystemWindowInsetBottom();
                if (Build.VERSION.SDK_INT >= 28) {
                    DisplayCutout cutout = insets.getDisplayCutout();
                    if (cutout != null) {
                        left = Math.max(left, cutout.getSafeInsetLeft());
                        top = Math.max(top, cutout.getSafeInsetTop());
                        right = Math.max(right, cutout.getSafeInsetRight());
                        bottom = Math.max(bottom, cutout.getSafeInsetBottom());
                    }
                }
            }
            // System gestures remain available over fullscreen content. Only
            // visible bars and physical cutouts need layout space.
            setInsets(left, top, right, bottom);
            view.post(originalAudio::resize);
            return insets;
        });
        window.getDecorView().requestApplyInsets();
        window.getDecorView().post(this::enterFullscreen);
        subscreen.start();
    }

    private void enterFullscreen() {
        Window window = getWindow();
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController controller = window.getInsetsController();
            if (controller != null) {
                controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                controller.hide(WindowInsets.Type.systemBars());
            }
        } else {
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) enterFullscreen();
    }

    @Override
    public void onBackPressed() {
        requestBack();
    }

    /**
     * 手柄输入**不在这里处理**，尽管直觉上应该在这儿。
     *
     * <p>{@link NativeActivity} 通过 InputEventReceiver 直接从 InputQueue 取事件交给
     * native，完全绕过 View 的 dispatch* 通路。真机实测：这两个重写从头到尾一次都没
     * 被调用过（这里原本还试过 dispatchGenericMotionEvent + Log.e 打点，按十字键时
     * 一条日志都不出），所以早期写的「在这里吞掉摇杆 / 读 hat 轴」都是死代码。
     *
     * <p>摇杆在 Rust 侧处理：winit 把 MotionEvent 转成 {@code Touch} 时保留了
     * device_id，手指恒为 -1、手柄是真实设备号，且手柄只发 Moved、x/y 就是归一化轴值。
     * 见 {@code runtime::pad_command}。按键走 winit 的 KeyEvent 分支。
     *
     * <p>十字键也一样——但上游 winit 只读 x/y（摇杆轴），这台机器的 D-pad 走
     * {@code ABS_HAT0X/Y}，会被整条丢掉。`vendor/winit` 里打了处补丁把 hat 补进
     * 坐标，所以这里不需要再做任何事。
     */


    @Override
    protected void onPause() {
        subscreen.suspend();
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        subscreen.resume();
    }

    @Override
    protected void onDestroy() {
        // Wake winit before NativeActivity waits for the Rust thread to return.
        requestExit();
        subscreen.stop();
        originalAudio.close();
        hdArtwork.close();
        super.onDestroy();
        // winit allows one event loop per process. The next launch gets a fresh
        // game process, including after the user removes the task from Recents.
        Process.killProcess(Process.myPid());
    }
}
