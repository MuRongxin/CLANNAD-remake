package org.springhill.clannadremake;

import android.app.ActivityManager;
import android.app.NativeActivity;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Insets;
import android.hardware.input.InputManager;
import android.view.InputDevice;
import android.util.SparseBooleanArray;
import android.os.Build;
import android.os.Bundle;
import android.os.Process;
import android.view.DisplayCutout;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

public final class GameActivity extends NativeActivity {
    static { System.loadLibrary("clannad_remake"); }
    private static native void gamepadRemoved();
    private final SparseBooleanArray controllers = new SparseBooleanArray();
    private final InputManager.InputDeviceListener controllerListener = new InputManager.InputDeviceListener() {
        public void onInputDeviceAdded(int id) {
            InputDevice pad = InputDevice.getDevice(id);
            if (pad != null && pad.supportsSource(InputDevice.SOURCE_GAMEPAD)) controllers.put(id, true);
        }
        public void onInputDeviceChanged(int id) { onInputDeviceAdded(id); }
        public void onInputDeviceRemoved(int id) {
            if (controllers.get(id)) {
                controllers.delete(id);
                gamepadRemoved();
            }
        }
    };
    private static native void requestExit();
    private static native void requestBack();
    private static native void setArtworkBudget(int mib);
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
    static native void subscreenState(int state);
    private final Subscreen subscreen = new Subscreen(this);
    /** Rust 每帧推来的面板快照。 */
    public void updateSubscreen(String panel) { subscreen.update(panel); }
    void subscreenTap(String command) { subscreenCommand(command); }
    /** 上屏要求下屏滚一格历史浮层。参数是「几格」，正数往下。 */
    void nudgeSubscreen(String steps) { subscreen.nudge(steps); }
    void notifySubscreenState(int state) { subscreenState(state); }
    /**
     * 无障碍宿主与内置 TTS。读屏没开时两者都是零开销：宿主 GONE，TTS 从不实例化。
     *
     * <p>宿主是 {@link android.view.View} 的子类，<b>绝不能</b>写在字段初始化器里：
     * Activity 的字段初始化器跑在 {@code attachBaseContext()} 之前，此时
     * {@code ContextWrapper.mBase} 还是 null，而 {@code View(Context)} 内部要取
     * {@code getResources()} / {@code ViewConfiguration.get(context)}——普通玩家一启动
     * 游戏就会吃到 {@link NullPointerException}。一律在 {@code onCreate()} 里构造。
     */
    private AccessibilityHost accessibility;
    private final AccessibilitySpeech accessibilitySpeech = new AccessibilitySpeech(this);
    /** 读屏状态变化（触摸浏览或语音反馈服务）。运行在 UI 线程，Rust 侧只入队。 */
    static native void a11yScreenReaderState(boolean active);
    /** 读屏对某个虚拟节点执行了动作；{@code customId} 为 -1 表示只有标准动作。 */
    static native void a11yNodeAction(long nodeId, int action, int customId);
    /** 内置 TTS 的一条播报结束：读完、报错与被打断都必须回调。 */
    static native void a11ySpeechFinished(long generation);
    /** Rust 在语义树脏变更时推来的整页快照（窗口物理像素）。 */
    public void updateAccessibilityTree(String json) {
        AccessibilityHost host = accessibility;
        if (host != null) host.updateTree(json);
    }
    public void announceAccessibility(String text, boolean assertive) {
        AccessibilityHost host = accessibility;
        if (host != null) host.announce(text, assertive);
    }
    /**
     * Rust 停用无障碍（面板切到「关闭」或读屏被关掉）时清掉 Java 侧残留的树。
     * 不清的话 TalkBack 会永久停在一棵已经作废的面板树上，点哪都不动。
     */
    public void clearAccessibilityTree() {
        AccessibilityHost host = accessibility;
        if (host != null) host.clearTree();
    }
    /** 主屏无障碍激活时抑制副屏朗读：主屏的虚拟树已经完整表达了同一段对白。 */
    public void setSubscreenAccessibilitySuppressed(boolean suppressed) {
        subscreen.setAccessibilitySuppressed(suppressed);
    }
    public void speakAccessibility(long generation, String text, String lang,
                                   float rate, float volume, boolean interrupt) {
        accessibilitySpeech.speak(generation, text, lang, rate, volume, interrupt);
    }
    public void stopAccessibilitySpeech() { accessibilitySpeech.stop(); }
    private final OriginalAudio originalAudio = new OriginalAudio(this);
    public String openingAudioTool() { return getApplicationInfo().nativeLibraryDir + "/libclannad_op_audio.so"; }
    public String listOriginalResources(String uri, boolean artwork) throws Exception { return originalAudio.list(uri, artwork); }
    public String originalArtDirectory(String candidate) { return originalAudio.artDirectory(candidate); }
    public void chooseOriginalArtDirectory() { originalAudio.chooseArt(); }
    public void rememberOriginalArtDirectory(String uri) { originalAudio.rememberArt(uri); }
    static native void originalArtPicked(String uri, String error);
    private static native void submitTimelineSearch(String text);
    private android.app.AlertDialog timelineSearch;

    public void editTimelineSearch(String query, boolean selectAll) {
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed() || timelineSearch != null) return;
            android.widget.EditText input = new android.widget.EditText(this);
            input.setSingleLine(true);
            input.setHint("搜索场景、人物或台词");
            input.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
                    | android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            input.setFilters(new android.text.InputFilter[]{new android.text.InputFilter.LengthFilter(80)});
            input.setText(query);
            if (selectAll) input.selectAll();
            else input.setSelection(input.length());

            android.app.AlertDialog dialog = new android.app.AlertDialog.Builder(this)
                    .setView(input)
                    .setNegativeButton("取消", null)
                    .setPositiveButton("搜索", (d, which) -> submitTimelineSearch(input.getText().toString()))
                    .create();
            input.setOnEditorActionListener((v, action, key) -> {
                if (action != android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
                        && (key == null || key.getKeyCode() != android.view.KeyEvent.KEYCODE_ENTER)) {
                    return false;
                }
                if (key == null || key.getAction() == android.view.KeyEvent.ACTION_UP) {
                    dialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE).performClick();
                }
                return true;
            });
            dialog.setOnDismissListener(d -> timelineSearch = null);
            dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
            input.requestFocus();
            timelineSearch = dialog;
            dialog.show();
        });
    }

    private static final int ART_PATCH_REQUEST = 2175;
    private static final Intent PATCH_CANCEL = new Intent();
    private static final Intent PATCH_ERROR = new Intent();
    // Only the UI thread owns this callback. Rust waits and copies on its worker.
    private java.util.concurrent.ArrayBlockingQueue<Intent> patchResult;

    private void completePatchPicker(Intent data) {
        if (patchResult != null) {
            patchResult.offer(data);
            patchResult = null;
        }
    }

    private Intent awaitArtDocument(Intent pick) throws InterruptedException {
        java.util.concurrent.ArrayBlockingQueue<Intent> result =
                new java.util.concurrent.ArrayBlockingQueue<>(1);
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed() || patchResult != null) {
                result.offer(PATCH_ERROR);
                return;
            }
            patchResult = result;
            try {
                startActivityForResult(pick, ART_PATCH_REQUEST);
            } catch (RuntimeException e) {
                completePatchPicker(PATCH_ERROR);
            }
        });
        return result.take();
    }

    // Called on the Rust worker. Only expose the completed PNG or ZIP to SAF.
    public int exportArtFile(String source) {
        try {
            java.io.File file = new java.io.File(source);
            Intent save = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            save.addCategory(Intent.CATEGORY_OPENABLE);
            save.setType(file.getName().endsWith(".zip") ? "application/zip" : "image/png");
            save.putExtra(Intent.EXTRA_TITLE, file.getName());
            save.addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            Intent data = awaitArtDocument(save);
            if (data == PATCH_CANCEL) return 0;
            android.net.Uri uri = data.getData();
            if (uri == null || !"content".equals(uri.getScheme())) return -1;
            try (java.io.InputStream in = new java.io.FileInputStream(file);
                 java.io.OutputStream out = getContentResolver().openOutputStream(uri, "wt")) {
                if (out == null) return -1;
                byte[] buf = new byte[65536];
                int n;
                while ((n = in.read(buf)) != -1) out.write(buf, 0, n);
            }
            return 1;
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return 0;
        } catch (java.io.IOException | RuntimeException error) {
            return -1;
        }
    }

    public int pickArtPatch(String folder, int mode) {
        try {
            Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            pick.addCategory(Intent.CATEGORY_OPENABLE);
            // Mode 4 accepts multiple patch ZIPs. Mode 0 is the settings editor.
            boolean batchZip = mode == 6;
            boolean zipOnly = mode == 5 || batchZip;
            boolean patchBatch = mode == 4 || batchZip;
            boolean allowZip = mode == 0 || patchBatch || zipOnly;
            pick.setType(allowZip ? "*/*" : "image/*");
            if (!allowZip) pick.putExtra(Intent.EXTRA_MIME_TYPES,
                    new String[]{"image/png", "image/webp"});
            pick.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, mode != 1 && mode != 5);
            pick.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            Intent data = awaitArtDocument(pick);
            if (data == PATCH_CANCEL) return 0;
            if (data == PATCH_ERROR) return -1;
            android.content.ClipData list = data.getClipData();
            int count = list == null ? 1 : list.getItemCount();
            if (count < 1 || count > 1024) return -2;
            byte[] buf = new byte[65536];
            long total = 0;
            boolean archives = false;
            for (int i = 0; i < count; i++) {
                android.net.Uri uri = list == null ? data.getData() : list.getItemAt(i).getUri();
                if (uri == null || !"content".equals(uri.getScheme())) return -1;
                String name;
                String column = android.provider.OpenableColumns.DISPLAY_NAME;
                try (android.database.Cursor cursor = getContentResolver().query(
                        uri, new String[]{column}, null, null, null)) {
                    if (cursor == null || !cursor.moveToFirst()) return -1;
                    name = cursor.getString(cursor.getColumnIndexOrThrow(column));
                }
                if (name == null || name.contains("/") || name.contains("\\")
                        || name.indexOf(0) >= 0 || name.length() > 255) return -2;
                String lower = name.toLowerCase(java.util.Locale.ROOT);
                boolean zip = lower.endsWith(".zip");
                if (zipOnly && !zip) return -2;
                if (i == 0) archives = zip;
                if (zip != archives) return -2;
                if (zip ? !allowZip || (!patchBatch && count != 1)
                        : !(lower.endsWith(".png") || lower.endsWith(".webp"))) return -2;
                java.io.File file = new java.io.File(folder, name);
                if (!file.createNewFile()) return -2;
                long length = 0;
                try (java.io.InputStream in = getContentResolver().openInputStream(uri);
                     java.io.OutputStream out = new java.io.FileOutputStream(file)) {
                    if (in == null) return -1;
                    int n;
                    while ((n = in.read(buf)) != -1) {
                        length += n;
                        total += n;
                        if (length > (zipOnly ? 2048L : zip ? 512L : 64L) << 20
                                || total > (batchZip ? 32L << 30 : zip ? 16L << 30 : 512L << 20)) return -3;
                        out.write(buf, 0, n);
                    }
                }
            }
            return count;
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return 0;
        } catch (java.io.IOException | RuntimeException error) {
            return -1;
        }
    }

    private static final int SAVE_REQUEST = 2174;
    private static native void saveDirectoryPicked(String uri, String error);
    public String listOriginalSaves(String uri) throws Exception { return originalAudio.listSaves(uri); }
    public String exportSaves(String destination, String local) throws Exception {
        return SaveExport.publish(getContentResolver(), android.net.Uri.parse(destination), new java.io.File(local));
    }
    public void chooseOriginalSaves(boolean writable) {
        runOnUiThread(() -> {
            try {
                Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                if (writable) intent.addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
                startActivityForResult(intent, SAVE_REQUEST);
            } catch (RuntimeException error) {
                saveDirectoryPicked("", "无法打开系统文件选择器");
            }
        });
    }
    public int openOriginalResource(String uri) throws java.io.IOException { return originalAudio.open(uri); }
    public void originalAudioStatus(String state, String detail) {
        originalAudio.status(state, detail);
        if (!"checking".equals(state)) runOnUiThread(() -> subscreen.gameReady("done".equals(state)));
    }
    private final HdArtwork hdArtwork = new HdArtwork(this);

    // Called from the version-check worker. Keep intent handling on the UI thread.
    public String pickChapterTree() throws InterruptedException {
        Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        pick.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        Intent result = awaitArtDocument(pick);
        if (result == PATCH_CANCEL) return "";
        return result == PATCH_ERROR || result.getData() == null ? null : result.getData().toString();
    }

    public String listChapterFiles(String uri) throws Exception { return originalAudio.listChapter(uri); }

    private boolean canInstallApk() {
        return Build.VERSION.SDK_INT < Build.VERSION_CODES.O
                || getPackageManager().canRequestPackageInstalls();
    }

    // Called only for an explicit tap. Returning from Settings must never
    // resume an install automatically; the APK is rechecked on the next tap.
    public int requestInstallPermission() {
        try {
            if (canInstallApk()) return 1;
            if (isFinishing() || isDestroyed() || !hasWindowFocus()) return -1;
            startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    android.net.Uri.parse("package:" + getPackageName())));
            return 0;
        } catch (RuntimeException unavailable) {
            return -1;
        }
    }

    public boolean installVerifiedApk(String path) {
        try {
            if (!canInstallApk() || isFinishing() || isDestroyed() || !hasWindowFocus()) return false;
            java.io.File apk = new java.io.File(path).getCanonicalFile();
            android.net.Uri uri = new android.net.Uri.Builder().scheme("content")
                    .authority(UpdateApkProvider.AUTHORITY)
                    .appendPath(apk.getParentFile().getName()).appendPath(apk.getName()).build();
            if (!apk.equals(UpdateApkProvider.resolve(this, uri))) return false;
            android.content.pm.PackageInfo info = getPackageManager().getPackageArchiveInfo(path, 0);
            if (info == null || !getPackageName().equals(info.packageName)) return false;
            startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(uri, UpdateApkProvider.TYPE)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
            return true;
        } catch (java.io.IOException | RuntimeException error) {
            return false;
        }
    }

    public boolean openRelease(String url) {
        if (!url.equals("https://github.com/MuRongxin/CLANNAD-remake/releases")
                && !url.startsWith("https://github.com/MuRongxin/CLANNAD-remake/releases/tag/")) return false;
        java.util.concurrent.FutureTask<Boolean> open = new java.util.concurrent.FutureTask<>(() -> {
            if (isFinishing() || isDestroyed()) return false;
            startActivity(new Intent(Intent.ACTION_VIEW, android.net.Uri.parse(url)));
            return true;
        });
        runOnUiThread(open);
        try {
            return open.get(5, java.util.concurrent.TimeUnit.SECONDS);
        } catch (Exception unavailable) {
            open.cancel(false);
            return false;
        }
    }

    public void chooseHdPacks(boolean supplement) { hdArtwork.choose(supplement); }
    public void restoreHdPacks() { hdArtwork.restore(); }
    public long hdAssetZip(long generation, String path) throws java.io.IOException {
        return hdArtwork.assetZip(generation, path);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == ART_PATCH_REQUEST) {
            completePatchPicker(result == RESULT_OK && data != null ? data : PATCH_CANCEL);
            return;
        }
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
        InputManager inputs = getSystemService(InputManager.class);
        inputs.registerInputDeviceListener(controllerListener, null);
        for (int id : inputs.getInputDeviceIds()) controllerListener.onInputDeviceAdded(id);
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
        // 宿主铺在内容区最上层（SurfaceView 之上、Dialog 之下），本身不画任何像素。
        // 必须在 onCreate 里构造：字段初始化器早于 attachBaseContext，View 构造器会 NPE。
        accessibility = new AccessibilityHost(this);
        accessibility.attach((ViewGroup) findViewById(android.R.id.content));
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

    // Called from android_main after the game loop has stopped. Never wait
    // here: NativeActivity needs that same thread to acknowledge onPause.
    public void finishGame() {
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) return;
            if (isTaskRoot()) finishAndRemoveTask();
            else finish();
        });
    }

    @Override
    public void onConfigurationChanged(android.content.res.Configuration config) {
        super.onConfigurationChanged(config);
        View view = getWindow().getDecorView();
        view.requestLayout();
        view.requestApplyInsets();
        view.post(originalAudio::resize);
        enterFullscreen();
    }

    // Sample outside the render thread and recheck after temporary memory pressure.
    private final Runnable refreshBudget = new Runnable() {
        @Override public void run() {
            try {
                ActivityManager manager = getSystemService(ActivityManager.class);
                ActivityManager.MemoryInfo info = new ActivityManager.MemoryInfo();
                manager.getMemoryInfo(info);
                setArtworkBudget(HdArtwork.budgetMiB(info.totalMem, info.availMem, info.threshold,
                    manager.isLowRamDevice(), info.lowMemory));
            } catch (RuntimeException unavailable) {
                setArtworkBudget(0);
            }
            getWindow().getDecorView().postDelayed(this, 30000);
        }
    };

    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_RUNNING_LOW) setArtworkBudget(0);
    }

    @Override
    public void onLowMemory() {
        setArtworkBudget(0);
        super.onLowMemory();
    }

    @Override
    protected void onPause() {
        getWindow().getDecorView().removeCallbacks(refreshBudget);
        // A decoder may still be working after the last frame, before onStop.
        setArtworkBudget(0);
        accessibilitySpeech.stop();
        subscreen.suspend();
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        refreshBudget.run();
        // 进程可能在后台被换过读屏：回到前台必须重算一次。
        AccessibilityHost host = accessibility;
        if (host != null) host.refresh();
        subscreen.resume();
    }

    @Override
    protected void onDestroy() {
        // Wake winit before NativeActivity waits for the Rust thread to return.
        requestExit();
        if (timelineSearch != null) timelineSearch.dismiss();
        AccessibilityHost host = accessibility;
        if (host != null) host.detach();
        accessibility = null;
        accessibilitySpeech.shutdown();
        subscreen.stop();
        getSystemService(InputManager.class).unregisterInputDeviceListener(controllerListener);
        originalAudio.close();
        completePatchPicker(PATCH_CANCEL);
        hdArtwork.close();
        super.onDestroy();
        // winit allows one event loop per process. The next launch gets a fresh
        // game process, including after the user removes the task from Recents.
        Process.killProcess(Process.myPid());
    }
}
