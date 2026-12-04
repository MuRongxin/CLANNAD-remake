package org.springhill.clannadremake;

import android.app.Activity;
import android.app.Dialog;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.widget.*;
import java.io.IOException;
import java.util.Locale;
import org.json.JSONArray;

/** Only the user-selected document tree is traversed; media stays with its provider. */
final class OriginalAudio {
    static final int REQUEST = 2172;
    private final GameActivity activity;
    private Dialog dialog;
    private LinearLayout shell, reading, page, footer;
    private TextView header, status;
    private ScrollView scroll;
    private View bookmark;
    private String step = "", problem = "";
    private Uri candidate;
    private boolean accelerate, choosing;
    private static final int INK = 0xff264c3d, GREEN = 0xff28644f, PAPER = 0xfffbfaf2;
    OriginalAudio(GameActivity activity) {
        this.activity = activity;
    }

    String list(String location) throws Exception {
        Uri uri = Uri.parse(location);
        String id = DocumentsContract.isDocumentUri(activity, uri)
            ? DocumentsContract.getDocumentId(uri)
            : DocumentsContract.getTreeDocumentId(uri);
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(uri, id);
        JSONArray result = new JSONArray();
        try (Cursor cursor = activity.getContentResolver().query(children,
                 new String[] {Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME,
                     Document.COLUMN_MIME_TYPE},
                 null, null, null)) {
            if (cursor == null)
                throw new IOException("目录不可访问");
            int count = 0;
            while (cursor.moveToNext()) {
                if (++count > 100000)
                    throw new IOException("请选择具体的游戏目录");
                String name = cursor.getString(1);
                if (name == null || name.equals(".git"))
                    continue;
                boolean folder = Document.MIME_TYPE_DIR.equals(cursor.getString(2));
                String lower = name.toLowerCase(Locale.ROOT);
                if (!folder
                    && !(lower.endsWith(".nwa") || lower.endsWith(".ovk") || lower.endsWith(".wmv")
                        || lower.endsWith(".omv")))
                    continue;
                Uri child = DocumentsContract.buildDocumentUriUsingTree(uri, cursor.getString(0));
                result.put(new JSONArray().put(name).put(child.toString()).put(folder));
            }
        }
        return result.toString();
    }
    int open(String uri) throws IOException {
        try (ParcelFileDescriptor fd =
                 activity.getContentResolver().openFileDescriptor(Uri.parse(uri), "r")) {
            if (fd == null)
                throw new IOException("原版文件不可访问");
            return fd.detachFd();
        }
    }

    private int dp(int n) {
        return Math.round(n * activity.getResources().getDisplayMetrics().density);
    }
    private TextView text(String s, int size, boolean title) {
        TextView v = new TextView(activity);
        v.setText(s);
        v.setTextSize(size);
        v.setTextColor(INK);
        v.setTypeface(title ? Typeface.SERIF : Typeface.DEFAULT, title ? Typeface.BOLD : Typeface.NORMAL);
        v.setPadding(0, dp(3), 0, dp(3));
        return v;
    }
    private void body(String s) {
        page.addView(text(s, 15, false));
    }
    private void button(LinearLayout parent, String s, boolean primary, Runnable action) {
        Button b = new Button(activity);
        b.setAllCaps(false);
        b.setText(s);
        b.setTextSize(14);
        b.setTextColor(primary ? Color.WHITE : GREEN);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setMinHeight(dp(48));
        b.setMinimumHeight(dp(48));
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(primary ? GREEN : Color.TRANSPARENT);
        shape.setCornerRadius(dp(4));
        b.setBackground(shape);
        b.setPadding(dp(12), 0, dp(12), 0);
        b.setOnClickListener(v -> action.run());
        if (parent == footer && primary && footer.getChildCount() > 0) {
            footer.addView(new View(activity), new LinearLayout.LayoutParams(0, 1, 1));
        }
        parent.addView(b);
    }
    private void create() {
        if (dialog != null)
            return;
        dialog = new Dialog(activity);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setCanceledOnTouchOutside(false);
        dialog.setOnCancelListener(d -> activity.finish());
        dialog.setOnKeyListener((d, key, event) -> {
            if (key != android.view.KeyEvent.KEYCODE_BACK)
                return false;
            if (event.getAction() == android.view.KeyEvent.ACTION_UP) {
                switch (step) {
                    case "transfer":
                        show("welcome");
                        break;
                    case "select":
                        show("transfer");
                        break;
                    case "error":
                    case "denied":
                        show("select");
                        break;
                    default:
                        activity.finish();
                }
            }
            return true;
        });
        shell = new LinearLayout(activity);
        shell.setOrientation(LinearLayout.VERTICAL);
        GradientDrawable paper = new GradientDrawable();
        paper.setColor(PAPER);
        paper.setCornerRadius(dp(5));
        shell.setBackground(paper);
        shell.setClipToOutline(true);
        scroll = new ScrollView(activity);
        scroll.setFillViewport(true);
        shell.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        reading = new LinearLayout(activity);
        reading.setOrientation(LinearLayout.VERTICAL);
        reading.setGravity(Gravity.CENTER_VERTICAL);
        scroll.addView(reading);
        header = text("", 23, true);
        reading.addView(header);
        page = new LinearLayout(activity);
        page.setOrientation(LinearLayout.VERTICAL);
        reading.addView(page);
        View divider = new View(activity);
        divider.setBackgroundColor(0xffcddaca);
        shell.addView(divider, -1, dp(1));
        footer = new LinearLayout(activity);
        footer.setBackgroundColor(0xfff4f6ed);
        footer.setGravity(Gravity.RIGHT | Gravity.CENTER_VERTICAL);
        shell.addView(footer);
        FrameLayout card = new FrameLayout(activity);
        card.addView(shell, new FrameLayout.LayoutParams(-1, -1));
        android.graphics.Path shape = new android.graphics.Path();
        shape.moveTo(0, 0);
        shape.lineTo(12, 0);
        shape.lineTo(12, 20);
        shape.lineTo(6, 16);
        shape.lineTo(0, 20);
        shape.close();
        android.graphics.drawable.ShapeDrawable tag = new android.graphics.drawable.ShapeDrawable(
            new android.graphics.drawable.shapes.PathShape(shape, 12, 20));
        tag.getPaint().setColor(0xff568166);
        bookmark = new View(activity);
        bookmark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        bookmark.setBackground(tag);
        card.addView(bookmark, new FrameLayout.LayoutParams(dp(12), dp(20)));
        dialog.setContentView(card);
        Window w = dialog.getWindow();
        w.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        w.setDimAmount(.12f);
        w.addFlags(android.view.WindowManager.LayoutParams.FLAG_DIM_BEHIND);
        w.getDecorView().setSystemUiVisibility(
            activity.getWindow().getDecorView().getSystemUiVisibility());
        dialog.show();
        resize();
    }
    void resize() {
        if (dialog == null || !dialog.isShowing())
            return;
        View root = activity.getWindow().getDecorView();
        int left = 0, top = 0, rightInset = 0, bottom = 0;
        android.view.WindowInsets insets = root.getRootWindowInsets();
        if (insets != null) {
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets safe =
                    insets.getInsets(android.view.WindowInsets.Type.systemBars()
                        | android.view.WindowInsets.Type.displayCutout());
                left = safe.left;
                top = safe.top;
                rightInset = safe.right;
                bottom = safe.bottom;
            } else {
                left = insets.getSystemWindowInsetLeft();
                top = insets.getSystemWindowInsetTop();
                rightInset = insets.getSystemWindowInsetRight();
                bottom = insets.getSystemWindowInsetBottom();
                if (android.os.Build.VERSION.SDK_INT >= 28 && insets.getDisplayCutout() != null) {
                    android.view.DisplayCutout cutout = insets.getDisplayCutout();
                    left = Math.max(left, cutout.getSafeInsetLeft());
                    top = Math.max(top, cutout.getSafeInsetTop());
                    rightInset = Math.max(rightInset, cutout.getSafeInsetRight());
                    bottom = Math.max(bottom, cutout.getSafeInsetBottom());
                }
            }
        }
        int width = root.getWidth() - left - rightInset, height = root.getHeight() - top - bottom;
        if (width <= 0 || height <= 0)
            return;
        boolean phone = Math.min(width, height) < dp(600);
        int margin = dp(phone ? 4 : 20), w = width - margin * 2, h = height - margin * 2;
        if (!phone) {
            w = Math.min(w, dp(820));
            h = Math.min(h, dp(480));
        }
        Window window = dialog.getWindow();
        android.view.WindowManager.LayoutParams attr = window.getAttributes();
        if (attr.width != w || attr.height != h || attr.x != (left - rightInset) / 2
            || attr.y != (top - bottom) / 2) {
            attr.width = w;
            attr.height = h;
            attr.gravity = Gravity.CENTER;
            attr.x = (left - rightInset) / 2;
            attr.y = (top - bottom) / 2;
            window.setAttributes(attr);
        }
        int inset = Math.min(dp(44), Math.max(dp(14), w / 22));
        bookmark.setTranslationX(inset);
        reading.setPadding(inset, dp(24), inset, dp(12));
        footer.setPadding(inset, dp(4), inset, dp(4));
    }
    void status(String state, String detail) {
        activity.runOnUiThread(() -> {
            if (activity.isFinishing() || activity.isDestroyed())
                return;
            if (state.equals("done")) {
                if (candidate != null) {
                    commitGrant(candidate);
                    candidate = null;
                }
                if (dialog != null) {
                    dialog.dismiss();
                    dialog = null;
                }
                step = "";
                return;
            }
            if (state.equals("checking") && step.equals("checking") && status != null) {
                status.setText(detail);
                return;
            }
            problem = detail;
            show(state);
        });
    }
    private void show(String next) {
        if (activity.isFinishing() || activity.isDestroyed())
            return;
        create();
        step = next;
        status = null;
        page.removeAllViews();
        footer.removeAllViews();
        scroll.scrollTo(0, 0);
        resize();
        switch (next) {
            case "welcome":
                header.setText("先准备好原版游戏资源");
                body("手机版需要读取你自己的《CLANNAD》官方资源。remake 要依赖原版游戏才能启动。");
                body("在电脑上找到原版游戏的安装目录，下一步将整个文件夹复制到手机。");
                TextView help =
                    text("Steam「库」→ 右键《CLANNAD》→「管理」→「浏览本地文件」。", 14, false);
                button(page, "如何在 Steam 中找到原版？", false,
                    ()
                        -> help.setVisibility(
                            help.getVisibility() == View.VISIBLE ? View.GONE : View.VISIBLE));
                page.addView(help);
                help.setVisibility(View.GONE);
                button(footer, "下一步", true, () -> show("transfer"));
                break;
            case "transfer":
                header.setText("把原版游戏复制到手机");
                body("把电脑上的整个原版游戏文件夹复制到手机上，放在你自己容易找到的位置。");
                button(footer, "上一步", false, () -> show("welcome"));
                button(footer, "下一步", true, () -> show("select"));
                break;
            case "select":
                header.setText("选择手机上的原版目录");
                body("点击「选择文件夹」，选中手机上的原版游戏目录。");
                body("如果系统询问是否允许访问，请点「允许」，让 remake 读取其中的游戏资源。");
                CheckBox toggle = new CheckBox(activity);
                toggle.setText("游戏资源加速");
                toggle.setTextColor(INK);
                toggle.setChecked(accelerate);
                toggle.setOnCheckedChangeListener((b, v) -> accelerate = v);
                page.addView(toggle);
                body("默认直接读取所选目录。勾选后，进入游戏时会在后台将 remake "
                    + "必要的资源复制到应用目录，额外占用手机存储空间。不勾选也能正常游戏。");
                button(footer, "上一步", false, () -> show("transfer"));
                button(footer, "选择文件夹", true, this::choose);
                break;
            case "checking":
                header.setText("正在核验原版资源");
                status = text(problem, 15, false);
                page.addView(status);
                break;
            case "error":
                header.setText("请检查原版资源");
                body(problem);
                body("请确认选中完整的原版游戏文件夹。如果传输中断，请从电脑重新复制整个目录，再核验。");
                button(footer, "传输步骤", false, () -> show("transfer"));
                button(footer, "重选目录", candidate == null, this::choose);
                if (candidate != null)
                    button(footer, "重新核验", true, this::verify);
                break;
            default:
                header.setText("尚未获得目录读取权限");
                body("请打开你传到手机的原版游戏文件夹，并点「使用此文件夹」和「允许」。");
                button(footer, "传输步骤", false, () -> show("transfer"));
                button(footer, "重新选择", true, this::choose);
        }
    }
    private void choose() {
        if (choosing)
            return;
        try {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            intent.addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
            activity.startActivityForResult(intent, REQUEST);
            choosing = true;
        } catch (android.content.ActivityNotFoundException err) {
            problem = "此设备没有可用的系统文件管理器。请启用「文件」后重试。";
            show("error");
        }
    }
    void result(int result, Intent data) {
        choosing = false;
        if (result != Activity.RESULT_OK || data == null || data.getData() == null) {
            show("denied");
            return;
        }
        Uri selected = data.getData();
        try {
            activity.getContentResolver().takePersistableUriPermission(
                selected, Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } catch (SecurityException e) {
            show("denied");
            return;
        }
        android.content.SharedPreferences prefs = prefs();
        releaseUnless(
            prefs.getString("pending", null), selected.toString(), prefs.getString("active", null));
        prefs.edit().putString("pending", selected.toString()).apply();
        candidate = selected;
        verify();
    }
    private void verify() {
        problem = "正在读取所选目录…";
        show("checking");
        GameActivity.selectOriginalDirectory(candidate.toString(), accelerate);
    }
    private android.content.SharedPreferences prefs() {
        return activity.getSharedPreferences("original_audio_grants", 0);
    }
    private void releaseUnless(String old, String selected, String keep) {
        if (old != null && !old.equals(selected) && !old.equals(keep)) {
            try {
                activity.getContentResolver().releasePersistableUriPermission(
                    Uri.parse(old), Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (SecurityException ignored) {
            }
        }
    }
    private void commitGrant(Uri selected) {
        android.content.SharedPreferences p = prefs();
        releaseUnless(p.getString("active", null), selected.toString(), null);
        p.edit().putString("active", selected.toString()).remove("pending").apply();
    }
    void close() {
        if (dialog != null) {
            dialog.dismiss();
            dialog = null;
        }
    }
}
