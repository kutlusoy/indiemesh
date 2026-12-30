package com.kutlusoy.indiemesh;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.PendingIntent;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.view.Gravity;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.util.Collections;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The simple screens (IM-Clients: simple mode, IM-Clients: android step 4): a renderer of the answers of the node.
 * It holds no protocol or state logic and writes no sentence of its own.
 */
public final class SimpleActivity extends Activity {
    private static final int SCAN = 1;
    private static final int ATTACH = 5;
    private static final int EXPORT = 6;
    private static final int OWNER_FILE = 7;
    /** The field of the owner tile that takes the path of the chosen firmware file. */
    private EditText ownerFile;
    /** A received file waiting for the place the user picks. */
    private String exportId;
    private final java.util.Map<String, android.graphics.Bitmap> thumbs =
            java.util.Collections.synchronizedMap(new java.util.HashMap<>());
    private static final String ROOM_SCHEME = "indiemesh-room:";
    /** An invitation that was scanned or read from a picture: the Rooms page starts with it. */
    private String pendingInvite;
    private static final int SAVE_FILE = 2;
    private static final int OPEN_FILE = 3;
    /** The text of a backup file waiting to be written by the file picker. */
    private String pendingFile;
    private int sharesNeeded = 2;
    private int sharesTotal = 3;
    private EditText restoreCode;

    private Runnable contactDraw;
    private Button navPeople;
    private enum Screen { WELCOME, RESTORE, HOME, ADD, CONTACT, CHAT, ROOMS, BACKUP, SHARES, SETTINGS, OFFERS, EXPERT, LINKS }

    private static final long REFRESH_MS = 2_000;

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Handler ui = new Handler(Looper.getMainLooper());
    private Screen screen;
    private String contactAddress = "";
    private String contactName = "";
    private boolean held;
    /** An `indiemesh:` link that opened the app: the Add screen starts with it. */
    private String pendingLink;
    private boolean destroyed;
    private Runnable linksFill;

    private final Runnable linksRefresh = new Runnable() {
        @Override public void run() {
            if (screen == Screen.LINKS && linksFill != null) linksFill.run();
        }
    };

    private final Runnable chatRefresh = new Runnable() {
        @Override public void run() {
            if (screen == Screen.CHAT) loadChat();
        }
    };
    /** The open conversation: a contact (chat-*) or a room (room-*). */
    private boolean chatRoom;
    /** The conversation was opened from the message list, so Back returns there. */
    private boolean fromList;
    private LinearLayout chatLog;
    /** How many people of the room were heard lately, in the head of a room. */
    private TextView chatCount;
    private ScrollView chatScroll;
    private int chatShown = -1;
    /** The reader is at the end of the conversation, so the newest message stays in view. */
    private boolean chatStick = true;
    private String convSnapshot;
    private String linksSnapshot;

    private void chatToEnd() {
        if (chatScroll == null || chatLog == null) return;
        chatScroll.scrollTo(0, Math.max(0, chatLog.getHeight() - chatScroll.getHeight()));
    }
    private int homeLoud = -1;
    private int pingsSeen = -1;
    private String chatSnapshot;
    private final java.util.List<Uri> staged = new java.util.ArrayList<>();
    private LinearLayout chatTray;
    private android.widget.HorizontalScrollView chatTrayScroll;
    private static final int MAX_STAGED = 8;
    private final Runnable refresh = new Runnable() {
        @Override public void run() {
            if (screen == Screen.HOME && homeLoad != null) homeLoad.run();
        }
    };
    /** Fills the open Home page in place, so the page is not rebuilt (and does not flicker) on every refresh. */
    private Runnable homeLoad;

    @Override protected void attachBaseContext(android.content.Context base) {
        super.attachBaseContext(SimpleText.localized(base));
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Uri link = getIntent().getData();
        if (link != null && "indiemesh".equalsIgnoreCase(link.getScheme())) pendingLink = link.toString();
        if (SimpleHost.hasAccount(this)) {
            openAndShowHome();
            if (pendingLink != null && screen == Screen.HOME) show(Screen.ADD);
        } else {
            show(Screen.WELCOME);
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == SAVE_FILE && result == RESULT_OK && data != null && data.getData() != null && pendingFile != null) {
            try (java.io.OutputStream out = getContentResolver().openOutputStream(data.getData())) {
                out.write(pendingFile.getBytes(java.nio.charset.StandardCharsets.UTF_8));
                ask(() -> SimpleHost.get().ask("backup-done"), done -> note(done));
            } catch (java.io.IOException | RuntimeException e) {
                note(null);
            }
            pendingFile = null;
        } else if (request == OPEN_FILE && result == RESULT_OK && data != null && data.getData() != null) {
            try (java.io.InputStream in = getContentResolver().openInputStream(data.getData())) {
                java.io.ByteArrayOutputStream bytes = new java.io.ByteArrayOutputStream();
                byte[] chunk = new byte[1024];
                int n;
                while (bytes.size() < 8192 && (n = in.read(chunk)) > 0) bytes.write(chunk, 0, n);
                if (restoreCode != null) restoreCode.setText(bytes.toString("UTF-8").trim());
            } catch (java.io.IOException | RuntimeException e) {
                note(null);
            }
        }
        if (request == SCAN && result == RESULT_OK && data != null) {
            scanned(data.getStringExtra(ScanActivity.RESULT));
        }
        if (request == ATTACH && result == RESULT_OK && data != null && contactAddress != null) {
            if (data.getClipData() != null) {
                for (int i = 0; i < data.getClipData().getItemCount() && staged.size() < MAX_STAGED; i++) {
                    staged.add(data.getClipData().getItemAt(i).getUri());
                }
            } else if (data.getData() != null && staged.size() < MAX_STAGED) {
                staged.add(data.getData());
            }
            if (screen == Screen.CHAT) fillTray();
        }
        if (request == OWNER_FILE && result == RESULT_OK && data != null && data.getData() != null && ownerFile != null) {
            // The node reads a path, so the chosen file is copied into the app's cache first.
            java.io.File copy = new java.io.File(getCacheDir(), "owner-firmware.bin");
            try (java.io.InputStream in = getContentResolver().openInputStream(data.getData());
                 java.io.OutputStream out = new java.io.FileOutputStream(copy)) {
                byte[] chunk = new byte[16384];
                long total = 0;
                int n;
                while ((n = in.read(chunk)) > 0 && total < (64L << 20)) {
                    out.write(chunk, 0, n);
                    total += n;
                }
                ownerFile.setText(copy.getPath());
            } catch (java.io.IOException | RuntimeException e) {
                note(null);
            }
        }
        if (request == EXPORT && result == RESULT_OK && data != null && data.getData() != null && exportId != null) {
            exportFile(exportId, data.getData());
        }
    }

    /** A scanned text goes to the page that can use it: a room invitation to Rooms, anything else to Add. */
    private void scanned(String text) {
        if (text == null || !SimpleHost.hasAccount(this)) return;
        if (text.startsWith(ROOM_SCHEME)) {
            pendingInvite = text;
            show(Screen.ROOMS);
        } else {
            pendingLink = text;
            show(Screen.ADD);
        }
    }

    /** The picked files wait here, above the input, until Send: each can be taken out again. */
    private void fillTray() {
        if (chatTray == null) return;
        chatTray.removeAllViews();
        chatTrayScroll.setVisibility(staged.isEmpty() ? View.GONE : View.VISIBLE);
        for (Uri uri : new java.util.ArrayList<>(staged)) {
            android.widget.FrameLayout chip = new android.widget.FrameLayout(this);
            chip.setBackground(rounded(card(), line(), 14));
            View content;
            android.graphics.Bitmap preview = Attach.thumbnail(this, uri, 160);
            if (preview != null) {
                android.widget.ImageView image = new android.widget.ImageView(this);
                image.setImageBitmap(preview);
                image.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
                content = image;
            } else {
                TextView name = new TextView(this);
                name.setText(Attach.displayName(this, uri));
                name.setTextSize(12);
                name.setTextColor(ink());
                name.setGravity(Gravity.CENTER);
                name.setPadding(dp(6), dp(6), dp(6), dp(6));
                name.setMaxLines(3);
                name.setEllipsize(android.text.TextUtils.TruncateAt.END);
                content = name;
            }
            chip.addView(content, new android.widget.FrameLayout.LayoutParams(-1, -1));
            TextView drop = new TextView(this);
            drop.setText("\u2715");
            drop.setTextSize(12);
            drop.setTextColor(Color.WHITE);
            drop.setGravity(Gravity.CENTER);
            GradientDrawable dot = new GradientDrawable();
            dot.setShape(GradientDrawable.OVAL);
            dot.setColor(0xCC000000);
            drop.setBackground(dot);
            drop.setContentDescription(t("expert.svc.remove"));
            drop.setOnClickListener(v -> {
                staged.remove(uri);
                fillTray();
            });
            android.widget.FrameLayout.LayoutParams corner = new android.widget.FrameLayout.LayoutParams(dp(24), dp(24), Gravity.TOP | Gravity.END);
            corner.setMargins(0, dp(3), dp(3), 0);
            chip.addView(drop, corner);
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(dp(84), dp(84));
            params.rightMargin = dp(8);
            chatTray.addView(chip, params);
        }
    }

    /** Sends the waiting files one by one, then the text, in the order the person sees them. */
    private void sendStaged(java.util.List<Uri> picked, String message, EditText input) {
        String address = contactAddress;
        String sendCommand = chatRoom ? "room-file-send" : "file-send";
        String textCommand = chatRoom ? "room-send" : "chat-send";
        boolean[] failed = {false};
        ask(() -> {
            for (Uri uri : picked) {
                java.io.File copy = null;
                try {
                    copy = Attach.prepare(this, uri);
                    SimpleHost.Answer a = SimpleHost.get().ask(sendCommand, address, copy.getAbsolutePath());
                    if (a == null || !a.ok) failed[0] = true;
                } catch (java.io.IOException | RuntimeException e) {
                    failed[0] = true;
                } finally {
                    Attach.clean(copy);
                }
            }
            if (message.isEmpty()) return SimpleHost.get().ask("home");
            return SimpleHost.get().ask(textCommand, address, escape(message));
        }, answer -> {
            if (failed[0]) {
                android.widget.Toast.makeText(this, t("simple.error.file"), android.widget.Toast.LENGTH_LONG).show();
            } else if (answer == null || !answer.ok) {
                note(answer);
            }
            if (screen == Screen.CHAT) loadChat();
        });
        staged.clear();
        fillTray();
        input.setText("");
    }

    /** Writes a received file to the document the user chose. */
    private void exportFile(String id, Uri target) {
        ask(() -> {
            SimpleHost.Answer where = SimpleHost.get().ask("file-path", id);
            if (where == null || !where.ok || !where.values.containsKey("path")) return null;
            try (java.io.InputStream in = new java.io.FileInputStream(where.values.get("path"));
                 java.io.OutputStream out = getContentResolver().openOutputStream(target)) {
                byte[] chunk = new byte[16384];
                int n;
                while ((n = in.read(chunk)) > 0) out.write(chunk, 0, n);
                return where;
            } catch (java.io.IOException | RuntimeException e) {
                return null;
            }
        }, answer -> {
            if (answer == null) android.widget.Toast.makeText(this, t("simple.error.file"), android.widget.Toast.LENGTH_LONG).show();
        });
    }

    /** Shows a received file with the viewer the user picks, from a read only copy in the cache. */
    private void openFile(String id, String name) {
        ask(() -> {
            SimpleHost.Answer where = SimpleHost.get().ask("file-path", id);
            if (where == null || !where.ok || !where.values.containsKey("path")) return null;
            try {
                java.io.File dir = new java.io.File(getCacheDir(), "open");
                dir.mkdirs();
                java.io.File copy = new java.io.File(dir, id + "-" + name.replaceAll("[^A-Za-z0-9._-]", "_"));
                try (java.io.InputStream in = new java.io.FileInputStream(where.values.get("path"));
                     java.io.OutputStream out = new java.io.FileOutputStream(copy)) {
                    byte[] chunk = new byte[16384];
                    int n;
                    while ((n = in.read(chunk)) > 0) out.write(chunk, 0, n);
                }
                SimpleHost.Answer shown = new SimpleHost.Answer(true, "");
                shown.values.put("name", copy.getName());
                return shown;
            } catch (java.io.IOException | RuntimeException e) {
                return null;
            }
        }, answer -> {
            if (answer == null) {
                android.widget.Toast.makeText(this, t("simple.error.file"), android.widget.Toast.LENGTH_LONG).show();
                return;
            }
            String dot = name.contains(".") ? name.substring(name.lastIndexOf('.') + 1).toLowerCase(java.util.Locale.ROOT) : "";
            String mime = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(dot);
            Intent view = new Intent(Intent.ACTION_VIEW);
            view.setDataAndType(OpenProvider.uri(this, answer.values.get("name")), mime == null ? "*/*" : mime);
            view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            try {
                startActivity(Intent.createChooser(view, name));
            } catch (RuntimeException e) {
                android.widget.Toast.makeText(this, t("simple.error.file"), android.widget.Toast.LENGTH_LONG).show();
            }
        });
    }

    private void pickAttachment() {
        Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        pick.addCategory(Intent.CATEGORY_OPENABLE);
        pick.setType("*/*");
        pick.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        startActivityForResult(pick, ATTACH);
    }



    /** The QR code of `command` in a dialog, or the plain text when it does not fit. */
    private void showQr(String title, String text, String... command) {
        ask(() -> SimpleHost.get().ask(command), qr -> {
            if (qr == null || !qr.ok) {
                share(text);
                return;
            }
            ImageView big = new ImageView(this);
            big.setAdjustViewBounds(true);
            big.setImageBitmap(qrBitmap(qr));
            LinearLayout box = new LinearLayout(this);
            box.setPadding(dp(16), dp(16), dp(16), 0);
            box.addView(big, new LinearLayout.LayoutParams(-1, dp(280)));
            new AlertDialog.Builder(this).setTitle(title).setView(box)
                    .setPositiveButton(t("simple.dialog.back"), null)
                    .setNeutralButton(t("simple.home.share"), (d, w) -> share(text)).show();
        });
    }

    @Override protected void onResume() {
        super.onResume();
        if (SimpleHost.hasAccount(this)) {
            SimpleHost host = SimpleHost.get();
            if (host.open(this) && !held) {
                held = true;
                host.hold();
            }
        }
    }

    @Override protected void onPause() {
        if (held) {
            held = false;
            SimpleHost.get().release();
        }
        super.onPause();
    }

    @Override protected void onDestroy() {
        destroyed = true;
        ui.removeCallbacksAndMessages(null);
        worker.shutdownNow();
        super.onDestroy();
    }

    @Override public void onBackPressed() {
        switch (screen) {
            case SHARES:
                show(Screen.BACKUP);
                break;
            case ADD:
            case CONTACT:
            case BACKUP:
            case SETTINGS:
                show(Screen.HOME);
                break;
            case CHAT:
                show(chatRoom && !fromList ? Screen.ROOMS : Screen.HOME);
                break;
            case ROOMS:
            case LINKS:
                show(Screen.HOME);
                break;
            case EXPERT:
            case OFFERS:
                show(Screen.SETTINGS);
                break;
            case RESTORE:
                show(Screen.WELCOME);
                break;
            default:
                super.onBackPressed();
        }
    }

    private SharedPreferences prefs() {
        return getSharedPreferences("simple", MODE_PRIVATE);
    }

    private void openAndShowHome() {
        SimpleHost host = SimpleHost.get();
        if (!host.open(this)) {
            LinearLayout page = page();
            text(page, SimpleText.get(this, "simple.error.no_node"));
            setScreen(scroll(page));
            screen = Screen.WELCOME;
            return;
        }
        if (!held) {
            held = true;
            host.hold();
        }
        if (prefs().getBoolean("background", true)) SimpleService.start(this);
        // Without this permission (Android 13 and later) no alert is shown or heard at all.
        if (android.os.Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, 7);
        }
        show(Screen.HOME);
    }

    /** A short sound for news while the app is open (the background service rings when it runs). */
    private android.media.Ringtone tone;

    private void beep() {
        try {
            // The Ringtone object must stay referenced: a collected one stops at once, silently.
            if (tone != null) tone.stop();
            tone = android.media.RingtoneManager.getRingtone(this,
                    android.media.RingtoneManager.getDefaultUri(android.media.RingtoneManager.TYPE_NOTIFICATION));
            if (tone != null) {
                tone.setAudioAttributes(new android.media.AudioAttributes.Builder()
                        .setUsage(android.media.AudioAttributes.USAGE_NOTIFICATION)
                        .setContentType(android.media.AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build());
                tone.play();
                if (tone.isPlaying()) return;
            }
            // No default sound on this device: a short tone instead.
            new android.media.ToneGenerator(android.media.AudioManager.STREAM_NOTIFICATION, 80)
                    .startTone(android.media.ToneGenerator.TONE_PROP_BEEP, 200);
        } catch (RuntimeException ignored) {
            // No sound is better than a crash.
        }
    }

    // ---- views -----------------------------------------------------------------------

    private int dp(int value) {
        return (int) (value * getResources().getDisplayMetrics().density);
    }

    // One accent, rounded controls, light or dark like the system.
    // Colours of the logo: graphite and white, on a graphite (dark) or a white (light) ground.
    private int accent() { return Color.parseColor(night() ? "#F1F1F2" : "#444444"); }
    private int onAccent() { return Color.parseColor(night() ? "#1B1C1F" : "#FFFFFF"); }

    /** The look the owner chose: "light", "dark", or like the system. */
    private boolean night() {
        String theme = prefs().getString("theme", "");
        if (theme.equals("dark")) return true;
        if (theme.equals("light")) return false;
        return (getResources().getConfiguration().uiMode
                & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
                == android.content.res.Configuration.UI_MODE_NIGHT_YES;
    }

    private int bg() { return Color.parseColor(night() ? "#131416" : "#F4F4F5"); }
    private int card() { return Color.parseColor(night() ? "#1E2024" : "#FFFFFF"); }
    private int ink() { return Color.parseColor(night() ? "#F1F1F2" : "#1A1A1C"); }
    private int muted() { return Color.parseColor(night() ? "#9B9FA7" : "#646870"); }
    private int line() { return Color.parseColor(night() ? "#34373D" : "#E0E0E3"); }

    private GradientDrawable rounded(int fill, int stroke, int radiusDp) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(fill);
        shape.setCornerRadius(dp(radiusDp));
        shape.setStroke(dp(1), stroke);
        return shape;
    }

    private LinearLayout page() {
        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setPadding(dp(16), dp(16), dp(16), dp(16));
        return page;
    }

    private ScrollView scroll(LinearLayout page) {
        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(bg());
        scroll.addView(page);
        return scroll;
    }

    /** A round glyph, the hint and one button to start: shown where a list has nothing yet. */
    private void emptyState(LinearLayout page, String glyph, String hint, boolean withAdd) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setGravity(Gravity.CENTER_HORIZONTAL);
        box.setPadding(dp(16), dp(32), dp(16), dp(16));
        TextView icon = new TextView(this);
        icon.setText(glyph);
        icon.setTextSize(32);
        icon.setGravity(Gravity.CENTER);
        icon.setBackground(rounded(night() ? Color.parseColor("#2A2D33") : Color.parseColor("#ECEDEF"), 0, 40));
        box.addView(icon, new LinearLayout.LayoutParams(dp(80), dp(80)));
        TextView words = text(box, hint);
        words.setTextColor(muted());
        words.setGravity(Gravity.CENTER);
        words.setPadding(0, dp(16), 0, dp(12));
        if (withAdd) style(button(box, t("simple.home.add"), v -> show(Screen.ADD)), true);
        page.addView(box);
    }

    private TextView text(LinearLayout page, String text) {
        TextView view = new TextView(this);
        view.setText(text);
        view.setTextSize(16);
        view.setTextColor(ink());
        view.setPadding(0, dp(6), 0, dp(6));
        page.addView(view);
        return view;
    }

    /** The heading of a tile. */
    private TextView tileTitle(LinearLayout card, String text) {
        TextView view = text(card, text);
        view.setTextSize(18);
        view.setTypeface(null, android.graphics.Typeface.BOLD);
        return view;
    }

    private TextView title(LinearLayout page, String text) {
        TextView view = text(page, text);
        view.setTextSize(compact ? 18 : 24);
        view.setTypeface(null, android.graphics.Typeface.BOLD);
        return view;
    }

    private Button button(LinearLayout page, String text, View.OnClickListener action) {
        Button button = new Button(this);
        button.setText(text);
        button.setOnClickListener(action);
        style(button, false);
        if (text.equals(t("simple.dialog.back"))) {
            button.setBackground(null);
            button.setTextColor(muted());
            button.setTypeface(null, android.graphics.Typeface.NORMAL);
            button.setElevation(0);
        }
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.topMargin = dp(10);
        page.addView(button, params);
        return button;
    }

    private void style(Button button, boolean primary) {
        button.setAllCaps(false);
        button.setTextColor(primary ? onAccent() : ink());
        button.setBackground(primary ? rounded(accent(), accent(), 16) : rounded(card(), line(), 16));
        button.setMinHeight(dp(56));
        button.setMinimumHeight(dp(56));
        button.setTextSize(16);
        button.setTypeface(null, android.graphics.Typeface.BOLD);
        button.setPadding(dp(20), dp(12), dp(20), dp(12));
        button.setElevation(primary ? dp(2) : 0);
        button.setStateListAnimator(null);
    }

    /** A small heading above a field, so that a filled-in value is never a riddle. */
    private void fieldHeading(LinearLayout page, String heading) {
        TextView view = new TextView(this);
        view.setText(heading);
        view.setTextSize(13);
        view.setTypeface(null, android.graphics.Typeface.BOLD);
        view.setTextColor(muted());
        view.setPadding(dp(4), dp(10), 0, dp(2));
        page.addView(view);
    }

    private EditText field(LinearLayout page, String hint, boolean multiline) {
        if (!hint.isEmpty() && Character.isLetter(hint.charAt(0))) fieldHeading(page, hint);
        EditText edit = new EditText(this);
        edit.setHint(hint);
        edit.setSingleLine(!multiline);
        edit.setTextColor(ink());
        edit.setHintTextColor(muted());
        edit.setBackground(rounded(card(), line(), 12));
        edit.setPadding(dp(12), dp(10), dp(12), dp(10));
        edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | (multiline ? InputType.TYPE_TEXT_FLAG_MULTI_LINE : 0));
        page.addView(edit);
        return edit;
    }

    private String t(String key) {
        return SimpleText.get(this, key);
    }

    private void copy(String value) {
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        clipboard.setPrimaryClip(ClipData.newPlainText("IndieMesh", value));
    }

    private void share(String value) {
        Intent send = new Intent(Intent.ACTION_SEND);
        send.setType("text/plain");
        send.putExtra(Intent.EXTRA_TEXT, value);
        startActivity(Intent.createChooser(send, null));
    }

    private void note(SimpleHost.Answer answer) {
        String message = answer == null ? t("simple.error.retry") : SimpleText.get(this, answer);
        new AlertDialog.Builder(this).setMessage(message)
                .setPositiveButton(t("simple.dialog.back"), null).show();
    }

    /** Runs `request` off the main thread and hands its answer to `then` on it. */
    private <T> void ask(java.util.function.Supplier<T> request,
                     java.util.function.Consumer<T> then) {
        try {
            worker.execute(() -> {
                T answer = request.get();
                ui.post(() -> {
                    if (!destroyed) then.accept(answer);
                });
            });
        } catch (java.util.concurrent.RejectedExecutionException ignored) {
            // The screen is gone.
        }
    }

    // ---- screens ---------------------------------------------------------------------

    private void setScreen(View content) {
        View view = content;
        if (screen != Screen.HOME && screen != Screen.WELCOME && screen != Screen.CHAT
                && screen != Screen.SHARES) {
            // Every inner page has its way back at the top, always in the same place.
            LinearLayout frame = new LinearLayout(this);
            frame.setOrientation(LinearLayout.VERTICAL);
            frame.setBackgroundColor(bg());
            LinearLayout bar = new LinearLayout(this);
            bar.setOrientation(LinearLayout.HORIZONTAL);
            bar.setGravity(Gravity.CENTER_VERTICAL);
            bar.setBackgroundColor(card());
            bar.setOnClickListener(v -> onBackPressed());
            TextView arrow = new TextView(this);
            arrow.setText("\u2039");
            arrow.setTextSize(30);
            arrow.setTextColor(ink());
            arrow.setGravity(Gravity.CENTER);
            bar.addView(arrow, new LinearLayout.LayoutParams(dp(44), dp(44)));
            TextView label = new TextView(this);
            label.setText(t("simple.dialog.back"));
            label.setTextSize(16);
            label.setTextColor(ink());
            bar.addView(label);
            frame.addView(bar, new LinearLayout.LayoutParams(-1, -2));
            frame.addView(content, new LinearLayout.LayoutParams(-1, 0, 1f));
            view = frame;
        }
        setContentView(Edge.wrap(this, view, bg(), !night()));
    }

    /** "Last seen 5 min ago" for a contact row that carries the seconds, else plain "Offline". */
    private String seenText(String[] line) {
        if (line.length < 5 || line[4].isEmpty()) return t("simple.contact.offline");
        long ago = Math.max(0, parse(line[4]));
        String when;
        java.util.Map<String, String> n = new java.util.HashMap<>();
        if (ago < 90) when = t("simple.ago.now");
        else if (ago < 3600) { n.put("n", String.valueOf(ago / 60)); when = SimpleText.get(this, "simple.ago.minutes", n); }
        else if (ago < 86400) { n.put("n", String.valueOf(ago / 3600)); when = SimpleText.get(this, "simple.ago.hours", n); }
        else { n.put("n", String.valueOf(ago / 86400)); when = SimpleText.get(this, "simple.ago.days", n); }
        n = new java.util.HashMap<>();
        n.put("when", when);
        return SimpleText.get(this, "simple.contact.seen", n);
    }

    private void show(Screen next) {
        ui.removeCallbacks(refresh);
        ui.removeCallbacks(chatRefresh);
        ui.removeCallbacks(linksRefresh);
        if (next != Screen.CHAT) staged.clear();
        screen = next;
        switch (next) {
            case WELCOME: welcome(); break;
            case RESTORE: restore(); break;
            case HOME: home(); break;
            case ADD: add(); break;
            case CONTACT: contact(); break;
            case CHAT: chat(); break;
            case ROOMS: rooms(); break;
            case BACKUP: backup(); break;
            case SHARES: shares(); break;
            case SETTINGS: settings(); break;
            case OFFERS: offers(); break;
            case EXPERT: expert(); break;
            case LINKS: links(); break;
        }
    }

    private void welcome() {
        LinearLayout page = page();
        title(page, t("simple.welcome.title"));
        LinearLayout about = section(page);
        text(about, t("simple.welcome.body"));
        style(button(page, t("simple.welcome.start"), v -> openAndShowHome()), true);
        button(page, t("simple.welcome.restore"), v -> show(Screen.RESTORE));
        setScreen(scroll(page));
    }

    private void restore() {
        LinearLayout page = page();
        title(page, t("simple.restore.title"));
        LinearLayout form = section(page);
        EditText code = field(form, t("simple.restore.code"), true);
        restoreCode = code;
        button(form, t("simple.restore.file"), v -> {
            Intent open = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            open.addCategory(Intent.CATEGORY_OPENABLE);
            open.setType("*/*");
            startActivityForResult(open, OPEN_FILE);
        });
        EditText password = field(form, t("simple.restore.password"), false);
        password.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        TextView message = text(page, "");
        // The first press says which address the code opens; the second press with it restores.
        final String[] previewed = {""};
        style(button(page, t("simple.restore.start"), v -> {
            String typed = code.getText().toString();
            if (typed.trim().startsWith("indiemesh-backup:")) typed = typed.trim() + " " + password.getText();
            final String secret = typed;
            final boolean confirmed = secret.equals(previewed[0]);
            ask(() -> SimpleHost.get().restore(this, confirmed ? secret : "preview:" + secret), answer -> {
                if (answer.ok && "simple.restore.preview".equals(answer.key)) {
                    previewed[0] = secret;
                    message.setText(SimpleText.get(this, answer));
                } else if (answer.ok) {
                    previewed[0] = "";
                    code.setText("");
                    openAndShowHome();
                    note(answer);
                } else {
                    message.setText(SimpleText.get(this, answer));
                }
            });
        }), true);
        setScreen(scroll(page));
    }

    private int homeTab;
    /** The Chats tab of the bar; its label shows how many messages wait. */
    private Button navChats;

    /** The nodes this phone is connected to and what carries each link. */
    private void links() {
        linksSnapshot = null;
        LinearLayout page = page();
        title(page, t("simple.links.title"));
        LinearLayout list = new LinearLayout(this);
        list.setOrientation(LinearLayout.VERTICAL);
        page.addView(list, new LinearLayout.LayoutParams(-1, -2));
        setScreen(scroll(page));
        linksFill = () -> ask(() -> SimpleHost.get().ask("network"), network -> {
            if (network == null || screen != Screen.LINKS) return;
            StringBuilder sig = new StringBuilder();
            for (String[] row : network.lines) sig.append(java.util.Arrays.toString(row));
            if (sig.toString().equals(linksSnapshot)) {
                ui.postDelayed(linksRefresh, REFRESH_MS);
                return;
            }
            linksSnapshot = sig.toString();
            list.removeAllViews();
            int count = 0;
            for (String[] row : network.lines) {
                if (row.length >= 2 && row[0].equals("routes")) {
                    java.util.Map<String, String> reach = new java.util.HashMap<>();
                    reach.put("count", row[1]);
                    TextView total = text(list, SimpleText.get(this, "simple.links.reach", reach));
                    total.setTextColor(muted());
                }
            }
            for (String[] row : network.lines) {
                if (row.length < 4 || !row[0].equals("neighbour")) continue;
                count++;
                LinearLayout cell = new LinearLayout(this);
                cell.setOrientation(LinearLayout.VERTICAL);
                cell.setPadding(dp(16), dp(12), dp(16), dp(12));
                cell.setBackground(rounded(card(), line(), 20));
                TextView name = new TextView(this);
                name.setTextSize(17);
                name.setTypeface(null, android.graphics.Typeface.BOLD);
                name.setTextColor(ink());
                name.setText(row[1]);
                cell.addView(name);
                final String linkAddress = row.length >= 7 ? row[6] : "";
                if (!linkAddress.isEmpty()) {
                    name.setText(shortName(row[1], linkAddress));
                    cell.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("home"), home -> {
                        if (home == null) return;
                        for (String[] line : home.lines) {
                            if (line.length >= 4 && line[0].equals("contact") && line[2].equals(linkAddress)) {
                                contactName = line[1];
                                contactAddress = linkAddress;
                                show(Screen.CONTACT);
                                return;
                            }
                        }
                        pendingLink = linkAddress;
                        show(Screen.ADD);
                    }));
                }
                TextView how = new TextView(this);
                how.setTextSize(14);
                how.setTextColor(muted());
                String via = row[2].isEmpty() ? t("simple.links." + row[3]) : t("simple.links." + row[3]) + " \u00B7 " + row[2];
                String text = row.length >= 5 && !row[4].isEmpty() ? via + " \u00B7 v" + row[4] : via;
                if (row.length >= 8 && row[7].equals("1")) text = t("simple.links.board") + " \u00B7 " + text;
                how.setText(text);
                cell.addView(how);
                LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
                params.setMargins(0, 0, 0, dp(8));
                list.addView(cell, params);
            }
            if (count == 0) text(list, t("simple.links.empty"));
            ui.postDelayed(linksRefresh, REFRESH_MS);
        });
        linksFill.run();
    }

    private void home() {
        convSnapshot = null;
        LinearLayout chats = page();
        LinearLayout people = page();
        LinearLayout me = page();
        LinearLayout statusCard = new LinearLayout(this);
        statusCard.setOrientation(LinearLayout.VERTICAL);
        statusCard.setPadding(dp(18), dp(16), dp(18), dp(16));
        statusCard.setBackground(rounded(card(), line(), 24));
        LinearLayout statusRow = new LinearLayout(this);
        statusRow.setGravity(Gravity.CENTER_VERTICAL);
        View dot = new View(this);
        GradientDrawable dotShape = new GradientDrawable();
        dotShape.setShape(GradientDrawable.OVAL);
        dotShape.setColor(muted());
        dot.setBackground(dotShape);
        statusRow.addView(dot, new LinearLayout.LayoutParams(dp(12), dp(12)));
        TextView status = new TextView(this);
        status.setTextSize(20);
        status.setTypeface(null, android.graphics.Typeface.BOLD);
        status.setTextColor(ink());
        status.setPadding(dp(10), 0, 0, 0);
        statusRow.addView(status);
        statusCard.addView(statusRow);
        TextView counts = new TextView(this);
        counts.setTextSize(14);
        counts.setTextColor(muted());
        counts.setPadding(0, dp(6), 0, 0);
        statusCard.addView(counts);
        statusCard.setOnClickListener(v -> show(Screen.LINKS));
        chats.addView(statusCard, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout tiles = new LinearLayout(this);
        tiles.setOrientation(LinearLayout.VERTICAL);
        me.addView(tiles, 0);
        TextView[] tileValues = new TextView[4];
        String[] tileNames = {"simple.tile.contacts", "simple.tile.unread", "simple.tile.direct", "simple.tile.reachable"};
        for (int r = 0; r < 2; r++) {
            LinearLayout pair = new LinearLayout(this);
            for (int c = 0; c < 2; c++) {
                int i = r * 2 + c;
                LinearLayout tile = new LinearLayout(this);
                tile.setOrientation(LinearLayout.VERTICAL);
                tile.setPadding(dp(16), dp(12), dp(16), dp(12));
                tile.setBackground(rounded(card(), line(), 18));
                TextView name = new TextView(this);
                name.setText(t(tileNames[i]));
                name.setTextSize(13);
                name.setTextColor(muted());
                tileValues[i] = new TextView(this);
                tileValues[i].setText("0");
                tileValues[i].setTextSize(26);
                tileValues[i].setTypeface(null, android.graphics.Typeface.BOLD);
                tileValues[i].setTextColor(ink());
                tile.addView(name);
                tile.addView(tileValues[i]);
                LinearLayout.LayoutParams cell = new LinearLayout.LayoutParams(0, -2, 1);
                cell.setMargins(c == 0 ? 0 : dp(5), dp(5), c == 0 ? dp(5) : 0, dp(5));
                pair.addView(tile, cell);
            }
            tiles.addView(pair);
        }
        TextView address = text(me, "");
        address.setTextIsSelectable(true);
        address.setGravity(Gravity.CENTER);
        address.setTextColor(muted());
        TextView myName = text(me, "");
        myName.setGravity(Gravity.CENTER);
        myName.setTextColor(muted());
        ImageView code = new ImageView(this);
        code.setAdjustViewBounds(true);
        code.setMaxHeight(dp(240));
        code.setContentDescription(t("simple.home.my_address"));
        me.addView(code, 0, new LinearLayout.LayoutParams(-1, dp(240)));
        LinearLayout row = new LinearLayout(this);
        me.addView(row);
        Button copy = new Button(this);
        copy.setText(t("simple.home.copy"));
        style(copy, false);
        row.addView(copy, new LinearLayout.LayoutParams(0, -2, 1));
        Button share = new Button(this);
        share.setText(t("simple.home.share"));
        style(share, false);
        row.addView(share, new LinearLayout.LayoutParams(0, -2, 1));
        Button pair = button(me, t("simple.pair.show"), v -> ask(() -> SimpleHost.get().ask("qr", "pair"), qr -> {
            if (qr == null || !qr.ok) return;
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setPadding(dp(16), dp(16), dp(16), 0);
            ImageView big = new ImageView(this);
            big.setAdjustViewBounds(true);
            big.setImageBitmap(qrBitmap(qr));
            box.addView(big, new LinearLayout.LayoutParams(-1, dp(280)));
            TextView hint = new TextView(this);
            hint.setText(t("simple.pair.hint"));
            box.addView(hint);
            new AlertDialog.Builder(this).setTitle(t("simple.pair.show")).setView(box)
                .setPositiveButton(t("simple.dialog.back"), null).show();
        }));
        style(pair, true);
        LinearLayout banner = new LinearLayout(this);
        banner.setOrientation(LinearLayout.VERTICAL);
        chats.addView(banner);
        LinearLayout conversations = new LinearLayout(this);
        conversations.setOrientation(LinearLayout.VERTICAL);
        chats.addView(conversations);
        LinearLayout contacts = new LinearLayout(this);
        contacts.setOrientation(LinearLayout.VERTICAL);
        EditText search = new EditText(this);
        search.setSingleLine(true);
        search.setHint(t("simple.contacts.search"));
        search.setHintTextColor(muted());
        search.setTextColor(ink());
        search.setPadding(dp(16), dp(10), dp(16), dp(10));
        search.setBackground(rounded(card(), line(), 24));
        search.addTextChangedListener(new android.text.TextWatcher() {
            public void beforeTextChanged(CharSequence c, int a, int b, int d) { }
            public void onTextChanged(CharSequence c, int a, int b, int d) { }
            public void afterTextChanged(android.text.Editable e) {
                if (contactDraw != null) contactDraw.run();
            }
        });
        people.addView(search);
        LinearLayout requests = new LinearLayout(this);
        requests.setOrientation(LinearLayout.VERTICAL);
        people.addView(requests);
        people.addView(contacts);
        style(button(people, t("simple.home.add"), v -> show(Screen.ADD)), true);
        button(people, t("simple.room.rooms"), v -> show(Screen.ROOMS));
        Button pause = button(me, "", v -> {
            SimpleHost host = SimpleHost.get();
            host.setUserPaused(!host.userPaused());
            show(Screen.HOME);
        });
        button(me, t("simple.settings.title"), v -> show(Screen.SETTINGS));
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(bg());
        root.addView(scroll(homeTab == 0 ? chats : homeTab == 1 ? people : me), new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout bar = new LinearLayout(this);
        bar.setBackgroundColor(card());
        for (int i = 0; i < 3; i++) {
            final int tab = i;
            Button item = new Button(this);
            item.setText(t(i == 0 ? "simple.nav.chats" : i == 1 ? "simple.tile.contacts" : "simple.nav.me"));
            if (i == 0) navChats = item;
            if (i == 1) navPeople = item;
            item.setAllCaps(false);
            item.setBackgroundColor(Color.TRANSPARENT);
            item.setTextColor(homeTab == i ? ink() : muted());
            item.setTypeface(null, homeTab == i ? android.graphics.Typeface.BOLD : android.graphics.Typeface.NORMAL);
            item.setMinHeight(dp(56));
            item.setOnClickListener(v -> {
                homeTab = tab;
                show(Screen.HOME);
            });
            bar.addView(item, new LinearLayout.LayoutParams(0, -2, 1));
        }
        root.addView(bar, new LinearLayout.LayoutParams(-1, -2));
        setScreen(root);

        final boolean[] qrShown = {false};
        homeLoad = () -> ask(() -> SimpleHost.get().ask("home"), answer -> {
            if (screen != Screen.HOME) return;
            banner.removeAllViews();
            contacts.removeAllViews();
            if (answer == null || !answer.ok) {
                status.setText(t("simple.error.no_node"));
                ui.postDelayed(refresh, REFRESH_MS);
                return;
            }
            int loud = 0;
            for (String[] unreadRow : answer.lines) {
                if (unreadRow.length >= 3 && unreadRow[0].equals("unread") && !(unreadRow.length >= 4 && unreadRow[3].equals("1"))) {
                    loud += parse(unreadRow[2]);
                }
            }
            if (homeLoud >= 0 && loud > homeLoud && !prefs().getBoolean("background", true)) beep();
            homeLoud = loud;
            SimpleHost host = SimpleHost.get();
            pause.setText(t(host.userPaused() ? "simple.service.resume" : "simple.service.pause"));
            status.setText(host.userPaused() ? t("simple.service.paused")
                    : host.batteryPaused() ? t("simple.service.paused_battery")
                    : t(answer.field("status")));
            boolean linked = !host.userPaused() && !host.batteryPaused()
                    && !"simple.status.not_connected".equals(answer.field("status"));
            dotShape.setColor(linked ? Color.parseColor("#3DBE6C") : muted());
            ask(() -> SimpleHost.get().ask("network"), network -> {
                if (network == null || !network.ok) return;
                int direct = 0;
                for (String[] neighbour : network.lines) {
                    if (neighbour.length >= 2 && neighbour[0].equals("neighbour")
                            && !(neighbour.length >= 4 && neighbour[3].equals("routed"))) direct++;
                }
                String reachable = network.field("routes").isEmpty() ? "0" : network.field("routes");
                java.util.Map<String, String> numbers = new java.util.HashMap<>();
                numbers.put("direct", String.valueOf(direct));
                numbers.put("reachable", reachable);
                counts.setText(SimpleText.get(this, "simple.service.counts", numbers));
                tileValues[2].setText(String.valueOf(direct));
                tileValues[3].setText(reachable);
            });
            String mine = answer.field("address");
            address.setText(t("simple.home.my_address") + "\n" + mine);
            if (!qrShown[0]) {
                ask(() -> SimpleHost.get().ask("qr"), qr -> {
                    if (qr != null && qr.ok) {
                        code.setImageBitmap(qrBitmap(qr));
                        qrShown[0] = true;
                    }
                });
            }
            copy.setOnClickListener(v -> copy(mine));
            share.setOnClickListener(v -> share(mine));
            String shortForm = answer.field("short");
            if (shortForm != null && !shortForm.isEmpty()) {
                myName.setText(t("simple.home.my_name") + ": " + shortForm);
            }
            if ("1".equals(answer.field("backup"))) {
                TextView hint = text(banner, t("simple.backup.body"));
                hint.setOnClickListener(v -> show(Screen.BACKUP));
                button(banner, t("simple.backup.title"), v -> show(Screen.BACKUP));
            }
            java.util.Map<String, Integer> unread = new java.util.HashMap<>();
            for (String[] line : answer.lines) {
                if (line.length >= 3 && line[0].equals("unread")) unread.put(line[1], parse(line[2]));
            }
            // Waiting requests have a place of their own: the list below is redrawn on every search.
            requests.removeAllViews();
            int waiting = 0;
            for (String[] line : answer.lines) {
                if (line.length >= 4 && line[0].equals("request")) waiting++;
            }
            if (waiting > 0) {
                sectionLabel(requests, t("simple.request.heading") + " (" + waiting + ")");
                for (String[] line : answer.lines) {
                    if (line.length >= 4 && line[0].equals("request")) requestCard(requests, line[1], line[2], line[3]);
                }
            }
            if (navPeople != null) {
                navPeople.setText(t("simple.tile.contacts") + (waiting > 0 ? " (" + waiting + ")" : ""));
            }
            int count = 0;
            final java.util.List<String[]> book = new java.util.ArrayList<>();
            for (String[] line : answer.lines) {
                if (line.length < 4 || !line[0].equals("contact")) continue;
                count++;
                int flags = parse(line[3]);
                String state = (flags & 1) != 0 ? t("simple.contact.blocked")
                        : (flags & 4) != 0 ? t("simple.contact.repair")
                        : (flags & 2) != 0 ? t("simple.contact.online") : seenText(line);
                if ((flags & 8) != 0) state += " \u2022 \uD83D\uDD15";
                String name = line[1];
                String who = line[2];
                Integer news = unread.get(who);
                if (news != null && news > 0) {
                    state = SimpleText.get(this, "simple.chat.new",
                            Collections.singletonMap("count", String.valueOf(news))) + " \u2022 " + state;
                }
                book.add(new String[] {name, who, state, (flags & 2) != 0 ? "1" : "0"});
            }
            contactDraw = () -> {
                contacts.removeAllViews();
                String needle = search.getText().toString().trim().toLowerCase(java.util.Locale.ROOT);
                java.util.List<String[]> shown = new java.util.ArrayList<>();
                for (String[] entry : book) {
                    if (needle.isEmpty() || entry[0].toLowerCase(java.util.Locale.ROOT).contains(needle)
                            || shortName(entry[0], entry[1]).toLowerCase(java.util.Locale.ROOT).contains(needle)) {
                        shown.add(entry);
                    }
                }
                shown.sort((x, y) -> x[0].compareToIgnoreCase(y[0]));
                java.util.Set<String> loved = favourites();
                String[] groups = {"online", "favourites", "all"};
                // A contact stands in one place only: the first group it belongs to.
                java.util.Set<String> placed = new java.util.HashSet<>();
                for (String group : groups) {
                    String lastLetter = "";
                    boolean first = true;
                    for (String[] entry : shown) {
                        boolean in = group.equals("all") || (group.equals("online") ? entry[3].equals("1")
                                : loved.contains(entry[1]));
                        if (!in || !placed.add(entry[1])) continue;
                        if (group.equals("all")) {
                            String letter = entry[0].isEmpty() ? "#" : entry[0].substring(0, 1).toUpperCase(java.util.Locale.ROOT);
                            if (!letter.equals(lastLetter)) {
                                sectionLabel(contacts, letter);
                                lastLetter = letter;
                            }
                        } else if (first) {
                            sectionLabel(contacts, group.equals("online") ? t("simple.contact.online")
                                    : t("simple.contacts.favorites"));
                            first = false;
                        }
                        contactRow(contacts, entry[0], entry[2], shortName(entry[0], entry[1]),
                                entry[3].equals("1"), v -> {
                            contactName = entry[0];
                            contactAddress = entry[1];
                            show(Screen.CONTACT);
                        });
                    }
                }
            };
            contactDraw.run();
            if (count == 0) emptyState(contacts, "\uD83D\uDC65", t("simple.home.empty"), false);
            int unreadTotal = 0;
            for (int n : unread.values()) unreadTotal += n;
            if (navChats != null) {
                navChats.setText(t("simple.nav.chats") + (unreadTotal > 0 ? "  \u25CF " + unreadTotal : ""));
            }
            java.util.Map<String, String> names = new java.util.HashMap<>();
            for (String[] line : answer.lines) {
                if (line.length >= 4 && line[0].equals("contact")) names.put(line[2], line[1]);
            }
            ask(() -> {
                SimpleHost.Answer chatsAnswer = SimpleHost.get().ask("chats");
                SimpleHost.Answer roomsAnswer = SimpleHost.get().ask("rooms");
                // One list, newest first: the conversations and the rooms.
                java.util.List<Object[]> items = new java.util.ArrayList<>();
                if (chatsAnswer != null) {
                    for (String[] chat : chatsAnswer.lines) {
                        if (chat.length >= 7 && chat[0].equals("chat") && names.containsKey(chat[1])) {
                            items.add(new Object[] {parseLong(chat[3]), chat, Boolean.FALSE});
                        }
                    }
                }
                if (roomsAnswer != null) {
                    for (String[] room : roomsAnswer.lines) {
                        if (room.length >= 9 && room[0].equals("room")) {
                            // The same fields as a chat: address, counter, time, flags, unread, text.
                            String[] chat = {"room", room[1], "0", room[6], room[7].equals("1") ? "1" : "0", room[5],
                                    room[8].isEmpty() ? t("simple.chats.room.new") : room[8]};
                            items.add(new Object[] {parseLong(room[6]) == 0 ? Long.MAX_VALUE : parseLong(room[6]), chat, Boolean.TRUE, room[2]});
                        }
                    }
                }
                java.util.Collections.sort(items, (x, y) -> Long.compare((Long) y[0], (Long) x[0]));
                return items;
            }, listed -> {
                if (listed == null || screen != Screen.HOME) return;
                StringBuilder sig = new StringBuilder();
                for (Object[] item : listed) sig.append(java.util.Arrays.toString((String[]) item[1])).append(item[2]).append(item.length > 3 ? item[3] : "");
                if (sig.toString().equals(convSnapshot)) return;
                convSnapshot = sig.toString();
                conversations.removeAllViews();
                int shown = 0;
                for (Object[] item : listed) {
                    String[] chat = (String[]) item[1];
                    boolean isRoom = (Boolean) item[2];
                    conversationRow(conversations, isRoom ? (String) item[3] : names.get(chat[1]), chat[1], chat, isRoom);
                    shown++;
                }
                if (shown == 0) {
                    emptyState(conversations, "\uD83D\uDCAC", t("simple.chats.empty"), true);
                }
            });
            tileValues[0].setText(String.valueOf(count));
            tileValues[1].setText(String.valueOf(unreadTotal));
            ui.postDelayed(refresh, REFRESH_MS);
        });
        homeLoad.run();
    }

    /** One conversation of the message list: avatar, name, newest message, time and the unread badge. */
    private void conversationRow(LinearLayout list, String name, String address, String[] chat, boolean isRoom) {
        int flags = parse(chat[4]);
        int news = parse(chat[5]);
        boolean mine = (flags & 1) != 0;
        String preview = (flags & 4) != 0 ? "\uD83D\uDD14 " + t("simple.chat.ping")
                : (flags & 8) != 0 ? "\uD83D\uDCCE " + unescape(chat[6]).replace('\n', ' ')
                : unescape(chat[6]).replace('\n', ' ');
        if (mine && (flags & 8) == 0) preview = ((flags & 2) != 0 ? "\u2713 " : "\u2026 ") + preview;
        long ms = 0;
        try { ms = Long.parseLong(chat[3]); } catch (NumberFormatException ignored) { }
        java.util.Date when = new java.util.Date(ms);
        boolean today = android.text.format.DateUtils.isToday(ms);
        String stamp = today ? java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(when)
                : java.text.DateFormat.getDateInstance(java.text.DateFormat.SHORT).format(when);
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(12), dp(10), dp(12), dp(10));
        row.setBackground(rounded(card(), line(), 14));
        row.setOnClickListener(v -> {
            contactName = name;
            contactAddress = address;
            chatRoom = isRoom;
            fromList = true;
            homeTab = 0;
            show(Screen.CHAT);
        });
        // A long press offers to delete the conversation or to leave the room.
        row.setOnLongClickListener(v -> {
            String drop = t(isRoom ? "simple.room.leave" : "simple.chat.clear");
            new AlertDialog.Builder(this).setMessage(drop + ": " + name)
                    .setPositiveButton(drop, (d, w) -> ask(
                            () -> SimpleHost.get().ask(isRoom ? "room-leave" : "chat-clear", address), x -> show(Screen.HOME)))
                    .setNegativeButton(t("simple.expert.cancel"), null).show();
            return true;
        });
        row.addView(avatar(isRoom ? "#" : name, 18), new LinearLayout.LayoutParams(dp(44), dp(44)));
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(dp(12), 0, dp(8), 0);
        TextView first = new TextView(this);
        first.setText(name);
        first.setTextSize(16);
        first.setSingleLine(true);
        first.setEllipsize(android.text.TextUtils.TruncateAt.END);
        first.setTextColor(ink());
        first.setTypeface(null, news > 0 ? android.graphics.Typeface.BOLD : android.graphics.Typeface.NORMAL);
        TextView second = new TextView(this);
        second.setText(preview);
        second.setTextSize(14);
        second.setSingleLine(true);
        second.setEllipsize(android.text.TextUtils.TruncateAt.END);
        second.setTextColor(news > 0 ? ink() : muted());
        words.addView(first);
        words.addView(second);
        row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        LinearLayout side = new LinearLayout(this);
        side.setOrientation(LinearLayout.VERTICAL);
        side.setGravity(Gravity.END);
        TextView time = new TextView(this);
        time.setText(stamp);
        time.setTextSize(12);
        time.setTextColor(news > 0 ? ink() : muted());
        side.addView(time);
        if (news > 0) {
            TextView badge = new TextView(this);
            badge.setText(String.valueOf(news));
            badge.setTextSize(12);
            badge.setTypeface(null, android.graphics.Typeface.BOLD);
            badge.setTextColor(onAccent());
            badge.setGravity(Gravity.CENTER);
            badge.setMinWidth(dp(22));
            badge.setPadding(dp(7), dp(2), dp(7), dp(2));
            badge.setBackground(rounded(accent(), accent(), 11));
            LinearLayout.LayoutParams badgeParams = new LinearLayout.LayoutParams(-2, -2);
            badgeParams.topMargin = dp(4);
            side.addView(badge, badgeParams);
        }
        row.addView(side, new LinearLayout.LayoutParams(-2, -2));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(8);
        list.addView(row, params);
    }

    /** A round avatar with the initial; the colour follows the name. */
    private TextView avatar(String name, int textSp) {
        TextView avatar = new TextView(this);
        avatar.setGravity(Gravity.CENTER);
        avatar.setTextColor(Color.WHITE);
        avatar.setTextSize(textSp);
        avatar.setText(name.isEmpty() ? "?" : name.substring(0, name.offsetByCodePoints(0, 1)).toUpperCase());
        GradientDrawable disc = new GradientDrawable();
        disc.setShape(GradientDrawable.OVAL);
        disc.setColor(Color.HSVToColor(new float[] {Math.abs(name.hashCode()) % 360, 0.5f, 0.78f}));
        avatar.setBackground(disc);
        return avatar;
    }

    /** A waiting contact request: who, their words, and the three answers. */
    private void requestCard(LinearLayout list, String who, String nick, String message) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(14), dp(12), dp(14), dp(12));
        card.setBackground(rounded(card(), line(), 14));
        String name = nick.isEmpty() ? who : nick;
        LinearLayout head = new LinearLayout(this);
        head.setGravity(Gravity.CENTER_VERTICAL);
        head.addView(avatar(name, 18), new LinearLayout.LayoutParams(dp(44), dp(44)));
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(dp(12), 0, 0, 0);
        TextView first = new TextView(this);
        first.setText(name);
        first.setTextSize(16);
        first.setTypeface(null, android.graphics.Typeface.BOLD);
        first.setTextColor(ink());
        words.addView(first);
        TextView second = new TextView(this);
        second.setText(nick.isEmpty() ? who : shortName(nick, who));
        second.setTextSize(12);
        second.setTextColor(muted());
        words.addView(second);
        head.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        card.addView(head);
        text(card, message);
        LinearLayout answers = new LinearLayout(this);
        Button accept = new Button(this);
        accept.setText(t("simple.request.accept"));
        style(accept, true);
        accept.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("request-accept", who, nick), done -> {
            note(done);
            show(Screen.HOME);
        }));
        Button ignore = new Button(this);
        ignore.setText(t("simple.request.decline"));
        style(ignore, false);
        ignore.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("request-decline", who), done -> show(Screen.HOME)));
        Button block = new Button(this);
        block.setText(t("simple.contact.block"));
        style(block, false);
        block.setTextColor(Color.parseColor("#D64545"));
        block.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("block", who), done -> show(Screen.HOME)));
        for (Button b : new Button[] {accept, ignore, block}) {
            b.setAllCaps(false);
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, -2, 1);
            p.rightMargin = dp(6);
            answers.addView(b, p);
        }
        card.addView(answers);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(8);
        list.addView(card, params);
    }

    /** `name@abc12345.indie`: the name with the short form of the address, to tell equal names apart. */
    private static String shortName(String name, String address) {
        String host = address.endsWith(".indie") ? address.substring(0, address.length() - 6) : address;
        if (host.length() < 8 || name.contains("@")) return name;
        return name + "@" + host.substring(0, 3) + host.substring(host.length() - 5) + ".indie";
    }

    private java.util.Set<String> favourites() {
        return new java.util.HashSet<>(prefs().getStringSet("favorites", new java.util.HashSet<>()));
    }

    private void sectionLabel(LinearLayout list, String label) {
        TextView view = new TextView(this);
        view.setText(label);
        view.setTextSize(13);
        view.setTypeface(null, android.graphics.Typeface.BOLD);
        view.setTextColor(muted());
        view.setPadding(dp(6), dp(14), 0, 0);
        list.addView(view);
    }

    /** A list row: round avatar with the initial, the name, a second line and the short address. */
    private void contactRow(LinearLayout list, String name, String state, String shortForm,
            View.OnClickListener action) {
        contactRow(list, name, state, shortForm, false, action);
    }

    /** A contact; `online` puts a green dot on the picture. */
    private void contactRow(LinearLayout list, String name, String state, String shortForm,
            boolean online, View.OnClickListener action) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(12), dp(10), dp(12), dp(10));
        row.setBackground(rounded(card(), line(), 14));
        row.setOnClickListener(action);
        android.widget.FrameLayout face = new android.widget.FrameLayout(this);
        face.addView(avatar(name, 18), new android.widget.FrameLayout.LayoutParams(dp(44), dp(44)));
        if (online) {
            View dot = new View(this);
            GradientDrawable green = new GradientDrawable();
            green.setShape(GradientDrawable.OVAL);
            green.setColor(Color.parseColor("#2EB872"));
            green.setStroke(dp(2), card());
            dot.setBackground(green);
            android.widget.FrameLayout.LayoutParams at = new android.widget.FrameLayout.LayoutParams(dp(14), dp(14));
            at.gravity = Gravity.BOTTOM | Gravity.END;
            face.addView(dot, at);
        }
        row.addView(face, new LinearLayout.LayoutParams(dp(44), dp(44)));
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(dp(12), 0, 0, 0);
        TextView first = new TextView(this);
        first.setText(name);
        first.setTextSize(16);
        first.setTextColor(ink());
        TextView second = new TextView(this);
        second.setText(state);
        second.setTextSize(13);
        second.setTextColor(muted());
        words.addView(first);
        words.addView(second);
        if (shortForm != null) {
            TextView third = new TextView(this);
            third.setText(shortForm);
            third.setTextSize(12);
            third.setTextColor(muted());
            words.addView(third);
        }
        row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(8);
        list.addView(row, params);
    }

    private static int parse(String number) {
        try {
            return Integer.parseInt(number);
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    /** The rows of the `qr` answer as a black and white bitmap with a quiet zone. */
    private static Bitmap qrBitmap(SimpleHost.Answer qr) {
        int n = qr.lines.size(), scale = 8, quiet = 4, side = (n + 2 * quiet) * scale;
        int[] pixels = new int[side * side];
        java.util.Arrays.fill(pixels, Color.WHITE);
        for (int y = 0; y < n; y++) {
            String[] line = qr.lines.get(y);
            String row = line.length > 1 ? line[1] : "";
            for (int x = 0; x < row.length() && x < n; x++) {
                if (row.charAt(x) != '1') continue;
                for (int dy = 0; dy < scale; dy++) {
                    for (int dx = 0; dx < scale; dx++) {
                        pixels[((y + quiet) * scale + dy) * side + (x + quiet) * scale + dx] = Color.BLACK;
                    }
                }
            }
        }
        return Bitmap.createBitmap(pixels, side, side, Bitmap.Config.ARGB_8888);
    }

    private void add() {
        LinearLayout page = page();
        title(page, t("simple.home.add"));
        LinearLayout form = section(page);
        tileTitle(form, t("simple.home.add"));
        button(form, t("simple.add.scan"), v -> startActivityForResult(
                new Intent(this, ScanActivity.class), SCAN));
        EditText address = field(form, t("simple.add.paste"), false);
        if (pendingLink != null) {
            address.setText(pendingLink);
            pendingLink = null;
        }
        EditText name = field(form, t("simple.add.name"), false);
        EditText message = field(form, t("simple.add.message"), true);
        hint(form, t("simple.add.ip.hint"));
        LinearLayout nearby = section(page);
        tileTitle(nearby, t("simple.add.nearby"));
        style(button(page, t("simple.home.add"), v -> {
            String a = address.getText().toString().trim();
            String n = name.getText().toString().trim();
            String m = message.getText().toString().trim().replace("\t", " ");
            if (a.contains("\t") || n.contains("\t") || a.isEmpty()) return;
            ask(() -> SimpleHost.get().ask("endpoint", a), kind -> {
                if (kind != null && "1".equals(kind.field("endpoint"))) {
                    ask(() -> SimpleHost.get().ask("add", a, ""), answer -> {
                        note(answer);
                        if (answer != null && answer.ok) show(Screen.HOME);
                    });
                    return;
                }
                java.util.Map<String, String> who = new java.util.HashMap<>();
                who.put("name", n.isEmpty() ? a : n);
                who.put("address", a);
                new AlertDialog.Builder(this).setMessage(SimpleText.get(this, "simple.add.confirm", who))
                    .setPositiveButton(t("simple.home.add"), (d, w) ->
                        ask(() -> m.isEmpty() ? SimpleHost.get().ask("add", a, n)
                                : SimpleHost.get().ask("request", a, n, m), answer -> {
                            note(answer);
                            if (answer != null && answer.ok) show(Screen.HOME);
                        }))
                    .setNegativeButton(t("simple.dialog.back"), null).show();
            });
        }), true);
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("nearby"), answer -> {
            if (answer == null || screen != Screen.ADD) return;
            boolean any = false;
            for (String[] line : answer.lines) {
                if (line.length >= 3 && line[0].equals("nearby")) any = true;
            }
            if (!any) text(nearby, t("simple.add.nobody"));
            for (String[] line : answer.lines) {
                if (line.length < 3 || !line[0].equals("nearby")) continue;
                String who = line[1];
                String nick = line[2].contains("@") ? line[2].substring(0, line[2].indexOf('@')) : "";
                button(nearby, line[2], v -> {
                    address.setText(who);
                    if (name.getText().length() == 0) name.setText(nick);
                });
            }
        });
    }

    private void contact() {
        LinearLayout page = page();
        TextView face = avatar(contactName, 34);
        LinearLayout.LayoutParams faceSize = new LinearLayout.LayoutParams(dp(88), dp(88));
        faceSize.gravity = Gravity.CENTER_HORIZONTAL;
        faceSize.topMargin = dp(8);
        page.addView(face, faceSize);
        TextView heading = title(page, contactName);
        heading.setGravity(Gravity.CENTER_HORIZONTAL);
        TextView shortLine = text(page, shortName(contactName, contactAddress));
        shortLine.setGravity(Gravity.CENTER_HORIZONTAL);
        shortLine.setTextColor(muted());
        TextView state = text(page, "");
        state.setGravity(Gravity.CENTER_HORIZONTAL);
        state.setTextColor(muted());
        TextView address = text(page, contactAddress);
        address.setTextIsSelectable(true);
        address.setTextSize(13);
        address.setTextColor(muted());
        address.setGravity(Gravity.CENTER_HORIZONTAL);
        LinearLayout behind = section(page);
        behind.setVisibility(View.GONE);
        ask(() -> SimpleHost.get().ask("population", contactAddress), answer -> {
            if (answer == null || screen != Screen.CONTACT) return;
            for (String[] line : answer.lines) {
                if (line.length < 3 || !line[0].equals("nearby")) continue;
                if (behind.getVisibility() == View.GONE) {
                    behind.setVisibility(View.VISIBLE);
                    tileTitle(behind, t("simple.contact.population"));
                }
                String who = line[1];
                String nick = line[2].contains("@") ? line[2].substring(0, line[2].indexOf('@')) : who;
                button(behind, line[2], v -> {
                    java.util.Map<String, String> info = new java.util.HashMap<>();
                    info.put("name", nick);
                    info.put("address", who);
                    new AlertDialog.Builder(this).setMessage(SimpleText.get(this, "simple.add.confirm", info))
                        .setPositiveButton(t("simple.home.add"), (d, w) ->
                            ask(() -> SimpleHost.get().ask("add", who, nick), added -> {
                                note(added);
                                if (added != null && added.ok) show(Screen.HOME);
                            }))
                        .setNegativeButton(t("simple.dialog.back"), null).show();
                });
            }
        });
        LinearLayout actions = section(page);
        style(button(actions, t("simple.chat.open"), v -> {
            chatRoom = false;
            fromList = false;
            show(Screen.CHAT);
        }), true);
        boolean loved = favourites().contains(contactAddress);
        button(actions, t(loved ? "simple.contact.unfavorite" : "simple.contact.favorite"), v -> {
            java.util.Set<String> set = favourites();
            if (!set.remove(contactAddress)) set.add(contactAddress);
            prefs().edit().putStringSet("favorites", set).apply();
            show(Screen.CONTACT);
        });
        LinearLayout more = new LinearLayout(this);
        more.setOrientation(LinearLayout.VERTICAL);
        more.setVisibility(View.GONE);
        button(actions, t("simple.contact.more"), v ->
                more.setVisibility(more.getVisibility() == View.GONE ? View.VISIBLE : View.GONE));
        actions.addView(more, new LinearLayout.LayoutParams(-1, -2));
        button(more, t("simple.contact.rename"), v -> {
            EditText rename = new EditText(this);
            rename.setSingleLine(true);
            rename.setText(contactName);
            new AlertDialog.Builder(this).setTitle(t("simple.contact.rename")).setView(rename)
                    .setPositiveButton(t("simple.dialog.save"), (d, w) -> {
                        String fresh = rename.getText().toString().trim();
                        ask(() -> SimpleHost.get().ask("rename", contactAddress, fresh), a -> {
                            if (a != null && a.ok) {
                                contactName = fresh;
                                show(Screen.CONTACT);
                            } else {
                                note(a);
                            }
                        });
                    })
                    .setNegativeButton(t("simple.expert.cancel"), null).show();
        });
        Button toggle = button(more, "", v -> { });
        Button mute = button(more, "", v -> { });
        fieldHeading(more, t("simple.caps.title"));
        hint(more, t("simple.caps.hint"));
        android.widget.Switch capRelay = toggle(more, t("simple.caps.relay"), t("simple.caps.relay.hint"));
        android.widget.Switch capInternet = toggle(more, t("simple.caps.internet"), t("simple.caps.internet.hint"));
        capRelay.setEnabled(false);
        capInternet.setEnabled(false);
        Button remove = button(more, t("simple.contact.remove"), v -> new AlertDialog.Builder(this)
                .setMessage(t("simple.contact.remove") + ": " + contactName)
                .setPositiveButton(t("simple.contact.remove"), (d, w) ->
                        ask(() -> SimpleHost.get().ask("remove", contactAddress), a -> show(Screen.HOME)))
                .setNegativeButton(t("simple.expert.cancel"), null).show());
        remove.setTextColor(Color.parseColor("#D64545"));
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("trust", contactAddress), answer -> {
            if (answer == null || screen != Screen.CONTACT) return;
            for (String[] l : answer.lines) {
                if (l.length < 5 || !l[0].equals("contact")) continue;
                capRelay.setChecked(l[3].equals("1"));
                capInternet.setChecked(l[4].equals("1"));
                capRelay.setEnabled(true);
                capInternet.setEnabled(true);
                android.widget.CompoundButton.OnCheckedChangeListener save = (b, on) -> ask(
                        () -> SimpleHost.get().ask("trust-set", contactAddress,
                                capRelay.isChecked() ? "1" : "0", capInternet.isChecked() ? "1" : "0"),
                        a -> { if (a == null || !a.ok) note(a); });
                capRelay.setOnCheckedChangeListener(save);
                capInternet.setOnCheckedChangeListener(save);
            }
        });
        ask(() -> SimpleHost.get().ask("home"), answer -> {
            if (answer == null || screen != Screen.CONTACT) return;
            boolean blocked = false;
            boolean online = false;
            boolean repair = false;
            boolean muted = false;
            String offline = t("simple.contact.offline");
            for (String[] line : answer.lines) {
                if (line.length >= 4 && line[0].equals("contact") && line[2].equals(contactAddress)) {
                    int flags = parse(line[3]);
                    offline = seenText(line);
                    blocked = (flags & 1) != 0;
                    online = (flags & 2) != 0;
                    repair = (flags & 4) != 0;
                    muted = (flags & 8) != 0;
                }
            }
            final String switchTo = muted ? "unmute" : "mute";
            mute.setText(t(muted ? "simple.contact.unmute" : "simple.contact.mute"));
            mute.setOnClickListener(v -> ask(
                    () -> SimpleHost.get().ask(switchTo, contactAddress), a -> show(Screen.CONTACT)));
            state.setText(blocked ? t("simple.contact.blocked")
                    : repair ? t("simple.contact.repair")
                    : online ? t("simple.contact.online") : offline);
            if (blocked) {
                toggle.setText(t("simple.contact.unblock"));
                toggle.setOnClickListener(v ->
                        ask(() -> SimpleHost.get().ask("unblock", contactAddress), a -> show(Screen.CONTACT)));
            } else {
                toggle.setText(t("simple.contact.block"));
                toggle.setOnClickListener(v -> new AlertDialog.Builder(this)
                        .setMessage(SimpleText.get(this, "simple.contact.block.confirm",
                                Collections.singletonMap("name", contactName)))
                        .setPositiveButton(t("simple.contact.block"), (d, w) ->
                                ask(() -> SimpleHost.get().ask("block", contactAddress), a -> show(Screen.CONTACT)))
                        .setNegativeButton(t("simple.expert.cancel"), null).show());
            }
        });
    }

    private static String unescape(String text) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '\\' && i + 1 < text.length()) {
                char n = text.charAt(++i);
                out.append(n == 'n' ? '\n' : n == 't' ? '\t' : n);
            } else {
                out.append(c);
            }
        }
        return out.toString();
    }

    private static String escape(String text) {
        return text.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t").replace("\r", "");
    }

    private void chat() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(bg());
        LinearLayout head = new LinearLayout(this);
        head.setGravity(Gravity.CENTER_VERTICAL);
        head.setPadding(dp(8), dp(10), dp(16), dp(10));
        head.setBackgroundColor(card());
        TextView back = new TextView(this);
        back.setText("\u2039");
        back.setTextSize(30);
        back.setTextColor(ink());
        back.setGravity(Gravity.CENTER);
        back.setOnClickListener(v -> show(chatRoom && !fromList ? Screen.ROOMS : Screen.HOME));
        head.addView(back, new LinearLayout.LayoutParams(dp(44), dp(44)));
        head.addView(avatar(contactName, 16), new LinearLayout.LayoutParams(dp(36), dp(36)));
        TextView who = new TextView(this);
        who.setText(contactName);
        who.setTextSize(18);
        who.setTypeface(null, android.graphics.Typeface.BOLD);
        who.setTextColor(ink());
        who.setPadding(dp(12), 0, 0, 0);
        if (!chatRoom) who.setOnClickListener(v -> show(Screen.CONTACT));
        head.addView(who, new LinearLayout.LayoutParams(0, -2, 1));
        chatCount = null;
        if (chatRoom) {
            chatCount = new TextView(this);
            chatCount.setTextSize(13);
            chatCount.setTextColor(muted());
            chatCount.setPadding(0, 0, dp(8), 0);
            head.addView(chatCount, new LinearLayout.LayoutParams(-2, -2));
        }
        if (!chatRoom) {
            TextView ping = new TextView(this);
            ping.setText("\uD83D\uDD14");
            ping.setTextSize(20);
            ping.setGravity(Gravity.CENTER);
            ping.setContentDescription(t("simple.chat.ping"));
            ping.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("chat-ping", contactAddress), a -> {
                if (a != null && !a.ok) note(a); else loadChat();
            }));
            head.addView(ping, new LinearLayout.LayoutParams(dp(40), dp(40)));
        }
        TextView more = new TextView(this);
        more.setText("\u22EE");
        more.setTextSize(22);
        more.setTextColor(muted());
        more.setGravity(Gravity.CENTER);
        more.setOnClickListener(v -> chatMenu());
        head.addView(more, new LinearLayout.LayoutParams(dp(40), dp(40)));
        root.addView(head);
        chatScroll = new ScrollView(this);
        chatLog = new LinearLayout(this);
        chatLog.setOrientation(LinearLayout.VERTICAL);
        chatLog.setPadding(dp(12), dp(8), dp(12), dp(8));
        chatScroll.addView(chatLog);
        chatStick = true;
        // The newest message stays in view while the end is where the reader is: when the
        // keyboard opens, a message arrives or a picture finishes loading.
        chatScroll.setOnScrollChangeListener((v, x, y, ox, oy) ->
                chatStick = chatLog.getHeight() - (y + chatScroll.getHeight()) < dp(48));
        View.OnLayoutChangeListener keepEnd = (v, a1, a2, a3, a4, a5, a6, a7, a8) -> {
            if (chatStick) chatScroll.post(this::chatToEnd);
        };
        chatScroll.addOnLayoutChangeListener(keepEnd);
        chatLog.addOnLayoutChangeListener(keepEnd);
        root.addView(chatScroll, new LinearLayout.LayoutParams(-1, 0, 1f));
        chatTrayScroll = new android.widget.HorizontalScrollView(this);
        chatTrayScroll.setPadding(dp(12), dp(8), dp(12), 0);
        chatTrayScroll.setHorizontalScrollBarEnabled(false);
        chatTray = new LinearLayout(this);
        chatTrayScroll.addView(chatTray);
        root.addView(chatTrayScroll, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(12), dp(8), dp(12), dp(8));
        EditText input = new EditText(this);
        input.setHint(t("simple.chat.hint"));
        input.setHintTextColor(muted());
        input.setTextColor(ink());
        input.setBackground(rounded(card(), line(), 22));
        input.setPadding(dp(16), dp(10), dp(16), dp(10));
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        input.setMaxLines(4);
        {
            TextView attach = new TextView(this);
            attach.setText("+");
            attach.setTextSize(28);
            attach.setTextColor(ink());
            attach.setGravity(Gravity.CENTER);
            attach.setContentDescription(t("simple.file.attach"));
            attach.setOnClickListener(v -> pickAttachment());
            row.addView(attach, new LinearLayout.LayoutParams(dp(44), dp(44)));
        }
        row.addView(input, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Button send = new Button(this);
        send.setText(t("simple.chat.send"));
        style(send, true);
        send.setOnClickListener(v -> {
            String message = input.getText().toString().trim();
            if (!staged.isEmpty()) {
                sendStaged(new java.util.ArrayList<>(staged), message, input);
                return;
            }
            if (message.isEmpty()) return;
            ask(() -> SimpleHost.get().ask(chatRoom ? "room-send" : "chat-send", contactAddress, escape(message)), answer -> {
                if (answer != null && answer.ok) {
                    input.setText("");
                    loadChat();
                } else {
                    note(answer);
                }
            });
        });
        LinearLayout.LayoutParams sendParams = new LinearLayout.LayoutParams(-2, dp(44));
        sendParams.leftMargin = dp(8);
        row.addView(send, sendParams);
        root.addView(row);
        setScreen(root);
        chatShown = -1;
        pingsSeen = -1;
        chatSnapshot = null;
        fillTray();
        loadChat();
    }

    /** Clear or leave, and for a room share the invitation. */
    private void chatMenu() {
        String drop = t(chatRoom ? "simple.room.leave" : "simple.chat.clear");
        java.util.List<String> names = new java.util.ArrayList<>();
        if (chatRoom) {
            names.add(t("simple.room.share"));
            names.add(t("simple.room.qr"));
        }
        names.add(drop);
        new AlertDialog.Builder(this).setItems(names.toArray(new String[0]), (d, which) -> {
            if (chatRoom && which == 0) {
                ask(() -> SimpleHost.get().ask("room-invite", contactAddress), a -> {
                    if (a != null && a.ok && a.values.containsKey("invite")) share(a.values.get("invite"));
                });
                return;
            }
            if (chatRoom && which == 1) {
                ask(() -> SimpleHost.get().ask("room-invite", contactAddress), a -> {
                    if (a != null && a.ok && a.values.containsKey("invite")) {
                        showQr(t("simple.room.qr"), a.values.get("invite"), "qr", "room", contactAddress);
                    }
                });
                return;
            }
            new AlertDialog.Builder(this)
                    .setMessage(drop + ": " + contactName)
                    .setPositiveButton(drop, (d2, w) -> {
                        if (chatRoom) {
                            ask(() -> SimpleHost.get().ask("room-leave", contactAddress), x -> show(Screen.ROOMS));
                        } else {
                            ask(() -> SimpleHost.get().ask("chat-clear", contactAddress), x -> loadChat());
                        }
                    })
                    .setNegativeButton(t("simple.expert.cancel"), null).show();
        }).show();
    }

    private void bubble(String body, String stamp, boolean mine, String author) {
        if (prefs().getString("chatstyle", "").equals("lines")) {
            lineEntry(body, stamp, mine, author);
            return;
        }
        LinearLayout cell = new LinearLayout(this);
        cell.setOrientation(LinearLayout.VERTICAL);
        cell.setPadding(dp(12), dp(8), dp(12), dp(6));
        cell.setBackground(rounded(mine ? accent() : card(), mine ? accent() : line(), 16));
        if (author != null && !author.isEmpty()) {
            // Every author has a colour of their own in a room, as in a chat on a channel.
            TextView who = new TextView(this);
            who.setText(author);
            who.setTextSize(13);
            who.setTypeface(null, android.graphics.Typeface.BOLD);
            who.setTextColor(Color.HSVToColor(new float[] {Math.abs(author.hashCode()) % 360, 0.6f, night() ? 0.95f : 0.65f}));
            cell.addView(who);
        }
        TextView words = new TextView(this);
        words.setText(body);
        words.setTextSize(16);
        words.setTextColor(mine ? onAccent() : ink());
        words.setTextIsSelectable(true);
        TextView time = new TextView(this);
        time.setText(stamp);
        time.setTextSize(11);
        time.setTextColor(mine ? onAccent() : muted());
        if (mine) time.setAlpha(0.7f);
        time.setGravity(Gravity.END);
        cell.addView(words);
        cell.addView(time);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-2, -2);
        params.gravity = mine ? Gravity.END : Gravity.START;
        params.topMargin = dp(4);
        params.leftMargin = mine ? dp(48) : 0;
        params.rightMargin = mine ? 0 : dp(48);
        chatLog.addView(cell, params);
    }

    /** The flat style: the name in its colour, under it the text with the time small behind it. */
    private void lineEntry(String body, String stamp, boolean mine, String author) {
        LinearLayout cell = new LinearLayout(this);
        cell.setOrientation(LinearLayout.VERTICAL);
        cell.setPadding(dp(4), dp(6), dp(4), dp(6));
        String name = mine ? t("simple.chat.you") : author != null && !author.isEmpty() ? author : contactName;
        TextView who = new TextView(this);
        who.setText(name);
        who.setTextSize(14);
        who.setTypeface(android.graphics.Typeface.MONOSPACE, android.graphics.Typeface.BOLD);
        who.setTextColor(mine ? muted() : Color.HSVToColor(new float[] {Math.abs(name.hashCode()) % 360, 0.6f, night() ? 0.95f : 0.65f}));
        cell.addView(who);
        android.text.SpannableStringBuilder line = new android.text.SpannableStringBuilder(body);
        int from = line.length();
        line.append("  ").append(stamp);
        line.setSpan(new android.text.style.RelativeSizeSpan(0.75f), from, line.length(), 0);
        line.setSpan(new android.text.style.ForegroundColorSpan(muted()), from, line.length(), 0);
        TextView words = new TextView(this);
        words.setText(line);
        words.setTextSize(16);
        words.setTextColor(ink());
        words.setTextIsSelectable(true);
        cell.addView(words);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(2);
        chatLog.addView(cell, params);
    }

    private static long parseLong(String text) {
        try { return Long.parseLong(text); } catch (NumberFormatException e) { return 0; }
    }

    private static String sizeText(long octets) {
        if (octets >= 1 << 20) return String.format(java.util.Locale.ROOT, "%.1f MB", octets / 1048576.0);
        return String.format(java.util.Locale.ROOT, "%d KB", Math.max(1, (octets + 1023) / 1024));
    }

    /** One file of the conversation: name, state, progress, answer buttons, and for a finished picture a preview. */
    private void fileCard(String[] f) {
        String id = f[1];
        boolean mine = f[2].equals("1");
        long size = parse(f[3]);
        long done = parse(f[4]);
        String state = f[5];
        String name = unescape(f[6]);
        LinearLayout cell = new LinearLayout(this);
        cell.setOrientation(LinearLayout.VERTICAL);
        cell.setPadding(dp(14), dp(10), dp(14), dp(10));
        cell.setBackground(rounded(card(), line(), 16));
        TextView title = new TextView(this);
        title.setText(name);
        title.setTextSize(16);
        title.setTypeface(null, android.graphics.Typeface.BOLD);
        title.setTextColor(ink());
        cell.addView(title);
        TextView sub = new TextView(this);
        String progress = chatRoom && mine && f.length >= 11 ? " \u00B7 " + f[10] + "/" + f[9] : "";
        sub.setText(sizeText(size) + " \u00B7 " + t("simple.file." + (state.equals("offered") && mine ? "waiting" : state)) + progress);
        if (chatRoom && !mine && f.length >= 9) {
            TextView author = new TextView(this);
            author.setText(unescape(f[8]));
            author.setTextSize(12);
            author.setTextColor(muted());
            cell.addView(author, 0);
        }
        sub.setTextSize(13);
        sub.setTextColor(muted());
        cell.addView(sub);
        if (state.equals("done")) {
            ask(() -> {
                if (thumbs.containsKey(id)) return null;
                SimpleHost.Answer where = SimpleHost.get().ask("file-path", id);
                if (where != null && where.ok && where.values.containsKey("path")) {
                    thumbs.put(id, Attach.thumbnail(where.values.get("path"), 320));
                }
                return null;
            }, x -> {
                android.graphics.Bitmap picture = thumbs.get(id);
                if (picture != null && cell.getTag() == null) {
                    cell.setTag(id);
                    android.widget.ImageView view = new android.widget.ImageView(this);
                    view.setImageBitmap(picture);
                    view.setAdjustViewBounds(true);
                    view.setPadding(0, dp(8), 0, 0);
                    cell.addView(view, new LinearLayout.LayoutParams(-2, dp(180)));
                }
            });
            cell.setOnClickListener(v -> new AlertDialog.Builder(this)
                    .setItems(new String[] {t("simple.file.open"), t("simple.file.save")}, (d, which) -> {
                        if (which == 0) {
                            openFile(id, name);
                        } else {
                            exportId = id;
                            Intent create = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                            create.addCategory(Intent.CATEGORY_OPENABLE);
                            create.setType("*/*");
                            create.putExtra(Intent.EXTRA_TITLE, name);
                            startActivityForResult(create, EXPORT);
                        }
                    }).show());
        } else if (state.equals("active") && size > 0) {
            android.widget.ProgressBar bar = new android.widget.ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
            bar.setMax(100);
            bar.setProgress((int) (done * 100 / size));
            cell.addView(bar, new LinearLayout.LayoutParams(-1, -2));
        } else if (state.equals("offered") && !mine) {
            LinearLayout answers = new LinearLayout(this);
            Button accept = new Button(this);
            accept.setText(t("simple.file.accept"));
            style(accept, true);
            accept.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("file-accept", id), a -> loadChat()));
            Button decline = new Button(this);
            decline.setText(t("simple.file.decline"));
            style(decline, false);
            decline.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("file-refuse", id), a -> loadChat()));
            LinearLayout.LayoutParams left = new LinearLayout.LayoutParams(0, dp(48), 1f);
            left.rightMargin = dp(6);
            LinearLayout.LayoutParams right = new LinearLayout.LayoutParams(0, dp(48), 1f);
            answers.addView(accept, left);
            answers.addView(decline, right);
            cell.addView(answers, new LinearLayout.LayoutParams(-1, -2));
        } else if (state.equals("refused") || state.equals("failed")) {
            cell.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("file-remove", id), a -> loadChat()));
        }
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(6);
        params.leftMargin = mine ? dp(48) : 0;
        params.rightMargin = mine ? 0 : dp(48);
        chatLog.addView(cell, params);
    }

    private void loadChat() {
        ask(() -> {
            SimpleHost.Answer log = SimpleHost.get().ask(chatRoom ? "room-log" : "chat-log", contactAddress, "0");
            if (log != null) {
                SimpleHost.Answer files = SimpleHost.get().ask(chatRoom ? "room-files" : "files", contactAddress);
                if (files != null) log.lines.addAll(files.lines);
                if (chatRoom) {
                    SimpleHost.Answer rooms = SimpleHost.get().ask("rooms");
                    if (rooms != null) {
                        for (String[] room : rooms.lines) {
                            if (room.length >= 6 && room[0].equals("room") && room[1].equals(contactAddress)) {
                                log.lines.add(new String[] {"members", room[4]});
                            }
                        }
                    }
                }
            }
            return log;
        }, answer -> {
            if (answer == null || screen != Screen.CHAT) return;
            StringBuilder same = new StringBuilder();
            for (String[] f : answer.lines) {
                same.append(String.join("\t", f)).append('\n');
                if (chatCount != null && f.length >= 2 && f[0].equals("members")) {
                    chatCount.setText("\uD83D\uDC65 " + SimpleText.get(this, "simple.room.members", java.util.Collections.singletonMap("count", f[1])));
                }
            }
            String snapshot = same.toString();
            if (snapshot.equals(chatSnapshot)) {
                ui.postDelayed(chatRefresh, REFRESH_MS);
                return;
            }
            chatSnapshot = snapshot;
            int pings = 0;
            for (String[] f : answer.lines) {
                if (f.length >= 5 && f[0].equals("msg") && (parse(f[2]) & 4) != 0 && (parse(f[2]) & 1) == 0) pings++;
            }
            if (pingsSeen >= 0 && pings > pingsSeen) beep();
            pingsSeen = pings;
            int keepY = chatScroll.getScrollY();
            final boolean stuck = chatStick;
            java.text.DateFormat clock = java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT);
            chatLog.removeAllViews();
            int count = 0;
            java.util.List<String[]> sent = new java.util.ArrayList<>();
            for (String[] f : answer.lines) {
                if (f.length >= 8 && f[0].equals("file")) sent.add(f);
            }
            java.util.Collections.sort(sent, (x, y) -> Long.compare(parseLong(x[7]), parseLong(y[7])));
            int next = 0;
            for (String[] line : answer.lines) {
                if (line.length < (chatRoom ? 6 : 5) || !line[0].equals("msg")) continue;
                int flags = parse(line[2]);
                boolean mine = (flags & 1) != 0;
                String mark = !mine || chatRoom ? "" : (flags & 2) != 0 ? " \u2713" : " \u2026";
                String body = (flags & 4) != 0 ? "\uD83D\uDD14 " + t("simple.chat.ping") : unescape(line[chatRoom ? 5 : 4]);
                String author = chatRoom && !mine ? line[4] : null;
                long ms = 0;
                try { ms = Long.parseLong(line[3]); } catch (NumberFormatException ignored) { }
                while (next < sent.size() && parseLong(sent.get(next)[7]) <= ms) {
                    fileCard(sent.get(next++));
                    count++;
                }
                bubble(body, clock.format(new java.util.Date(ms)) + mark, mine, author);
                count++;
            }
            while (next < sent.size()) {
                fileCard(sent.get(next++));
                count++;
            }
            if (count > 0) ask(() -> SimpleHost.get().ask(chatRoom ? "room-read" : "chat-read", contactAddress), a -> { });
            if (count == 0) {
                TextView empty = text(chatLog, t("simple.chat.empty"));
                empty.setTextColor(muted());
                empty.setGravity(Gravity.CENTER_HORIZONTAL);
            }
            final boolean toEnd = stuck || count != chatShown;
            chatShown = count;
            chatStick = toEnd;
            // Set before the next frame is drawn, so the list never shows at the top for a moment.
            chatLog.getViewTreeObserver().addOnPreDrawListener(new android.view.ViewTreeObserver.OnPreDrawListener() {
                @Override public boolean onPreDraw() {
                    chatLog.getViewTreeObserver().removeOnPreDrawListener(this);
                    if (toEnd) chatToEnd(); else chatScroll.scrollTo(0, keepY);
                    return true;
                }
            });
            ui.postDelayed(chatRefresh, REFRESH_MS);
        });
    }

    private void rooms() {
        LinearLayout page = page();
        title(page, t("simple.room.rooms"));
        LinearLayout list = new LinearLayout(this);
        list.setOrientation(LinearLayout.VERTICAL);
        page.addView(list);
        LinearLayout fresh = section(page);
        tileTitle(fresh, t("simple.room.new"));
        EditText name = field(fresh, t("simple.room.name"), false);
        EditText hours = field(fresh, t("simple.room.hours"), false);
        hours.setInputType(InputType.TYPE_CLASS_NUMBER);
        hours.setText("24");
        hint(fresh, t("simple.room.hours.hint"));
        button(fresh, t("simple.room.new"), v -> ask(
                () -> SimpleHost.get().ask("room-new", name.getText().toString().trim(),
                        hours.getText().toString().trim()), answer -> {
                    if (answer != null && answer.ok) {
                        if (answer.values.containsKey("invite")) share(answer.values.get("invite"));
                        show(Screen.ROOMS);
                    } else {
                        note(answer);
                    }
                }));
        LinearLayout join = section(page);
        tileTitle(join, t("simple.room.join"));
        EditText invite = field(join, t("simple.room.invite"), false);
        if (pendingInvite != null) {
            invite.setText(pendingInvite);
            pendingInvite = null;
        }
        button(join, t("simple.add.scan"), v -> startActivityForResult(
                new Intent(this, ScanActivity.class), SCAN));
        style(button(join, t("simple.room.join"), v -> ask(
                () -> SimpleHost.get().ask("room-join", invite.getText().toString().trim()), answer -> {
                    if (answer != null && answer.ok) show(Screen.ROOMS); else note(answer);
                })), true);
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("rooms"), answer -> {
            if (answer == null || screen != Screen.ROOMS) return;
            int count = 0;
            java.text.DateFormat when = java.text.DateFormat.getDateTimeInstance(
                    java.text.DateFormat.SHORT, java.text.DateFormat.SHORT);
            for (String[] line : answer.lines) {
                if (line.length < 6 || !line[0].equals("room")) continue;
                count++;
                String id = line[1];
                String title = line[2];
                long end = 0;
                try { end = Long.parseLong(line[3]); } catch (NumberFormatException ignored) { }
                int unread = parse(line[5]);
                String info = SimpleText.get(this, "simple.room.members",
                        Collections.singletonMap("count", line[4])) + " \u2022 "
                        + SimpleText.get(this, "simple.room.ends",
                        Collections.singletonMap("time", when.format(new java.util.Date(end))));
                if (unread > 0) {
                    info = SimpleText.get(this, "simple.chat.new",
                            Collections.singletonMap("count", String.valueOf(unread))) + " \u2022 " + info;
                }
                button(list, title + "\n" + info, v -> {
                    contactName = title;
                    contactAddress = id;
                    chatRoom = true;
                    fromList = false;
                    show(Screen.CHAT);
                });
            }
            if (count == 0) text(list, t("simple.room.empty"));
        });
    }

    private void backup() {
        LinearLayout page = page();
        title(page, t("simple.backup.title"));
        text(page, t("simple.backup.body"));
        hint(page, t("simple.backup.warn"));
        LinearLayout codeBox = section(page);
        text(codeBox, t("simple.backup.code"));
        TextView code = text(codeBox, "");
        code.setTextIsSelectable(true);
        code.setTextSize(14);
        code.setTypeface(android.graphics.Typeface.MONOSPACE);
        Button copy = button(codeBox, t("simple.home.copy"), v -> { });
        Button save = button(codeBox, t("simple.dialog.save"), v -> { });
        style(save, true);
        LinearLayout other = section(page);
        hint(other, t("simple.backup.file.hint"));
        EditText filePassword = field(other, t("simple.backup.password"), false);
        filePassword.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        LinearLayout friends = section(page);
        text(friends, t("simple.backup.friends"));
        EditText needed = field(friends, t("simple.backup.needed"), false);
        needed.setInputType(InputType.TYPE_CLASS_NUMBER);
        needed.setText(String.valueOf(sharesNeeded));
        EditText total = field(friends, t("simple.backup.total"), false);
        total.setInputType(InputType.TYPE_CLASS_NUMBER);
        total.setText(String.valueOf(sharesTotal));
        button(friends, t("simple.backup.friends"), v -> {
            sharesNeeded = parse(needed.getText().toString());
            sharesTotal = parse(total.getText().toString());
            show(Screen.SHARES);
        });
        button(other, t("simple.backup.file"), v -> {
            String word = filePassword.getText().toString();
            if (word.isEmpty()) return;
            ask(() -> SimpleHost.get().ask("backup-file", word), answer -> {
                if (answer == null || !answer.ok || !answer.values.containsKey("file")) {
                    note(answer);
                    return;
                }
                pendingFile = answer.values.get("file");
                Intent create = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                create.addCategory(Intent.CATEGORY_OPENABLE);
                create.setType("text/plain");
                create.putExtra(Intent.EXTRA_TITLE, "indiemesh-backup.txt");
                startActivityForResult(create, SAVE_FILE);
            });
        });
        button(page, t("simple.backup.later"), v ->
                ask(() -> SimpleHost.get().ask("backup-later"), a -> show(Screen.HOME)));
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("recovery-code"), answer -> {
            if (answer == null || !answer.ok || screen != Screen.BACKUP) {
                note(answer);
                return;
            }
            String secret = answer.key;
            code.setText(secret);
            copy.setOnClickListener(v -> copy(secret));
            save.setOnClickListener(v -> {
                share(secret);
                ask(() -> SimpleHost.get().ask("backup-done"), done -> {
                    note(done);
                    show(Screen.HOME);
                });
            });
        });
    }

    private void shares() {
        LinearLayout page = page();
        title(page, t("simple.backup.friends"));
        java.util.Map<String, String> counts = new java.util.HashMap<>();
        counts.put("needed", String.valueOf(sharesNeeded));
        counts.put("total", String.valueOf(sharesTotal));
        text(page, SimpleText.get(this, "simple.backup.friends.hint", counts));
        LinearLayout list = new LinearLayout(this);
        list.setOrientation(LinearLayout.VERTICAL);
        page.addView(list);
        button(page, t("simple.dialog.back"), v -> ask(() -> SimpleHost.get().ask("backup-done"), a -> show(Screen.HOME)));
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("backup-shares", String.valueOf(sharesNeeded), String.valueOf(sharesTotal)), answer -> {
            if (answer == null || !answer.ok || screen != Screen.SHARES) {
                note(answer);
                show(Screen.BACKUP);
                return;
            }
            for (String[] line : answer.lines) {
                if (line.length < 3 || !line[0].equals("share")) continue;
                String number = line[1];
                String value = line[2];
                String label = SimpleText.get(this, "simple.backup.share", Collections.singletonMap("n", number));
                LinearLayout one = section(list);
                text(one, label).setTypeface(null, android.graphics.Typeface.BOLD);
                TextView shown = text(one, value);
                shown.setTextIsSelectable(true);
                shown.setTextSize(13);
                shown.setTypeface(android.graphics.Typeface.MONOSPACE);
                button(one, t("simple.home.share"), v -> share(value));
            }
        });
    }

    private void settings() {
        LinearLayout page = page();
        title(page, t("simple.settings.title"));
        String chosen = prefs().getString("lang", "");
        String shown = t("simple.settings.language.system");
        for (String[] language : SimpleText.LANGUAGES) if (language[0].equals(chosen)) shown = language[1];
        LinearLayout general = section(page);
        button(general, t("simple.backup.title"), v -> show(Screen.BACKUP));
        button(general, t("simple.settings.language") + ": " + shown, v -> {
            String[] names = new String[SimpleText.LANGUAGES.length + 1];
            names[0] = t("simple.settings.language.system");
            for (int i = 0; i < SimpleText.LANGUAGES.length; i++) names[i + 1] = SimpleText.LANGUAGES[i][1];
            new AlertDialog.Builder(this).setTitle(t("simple.settings.language"))
                    .setItems(names, (d, which) -> {
                        prefs().edit().putString("lang", which == 0 ? "" : SimpleText.LANGUAGES[which - 1][0]).apply();
                        recreate();
                    }).show();
        });
        boolean linesStyle = prefs().getString("chatstyle", "").equals("lines");
        button(general, t("simple.settings.chatstyle") + ": " + t(linesStyle ? "simple.settings.chatstyle.lines" : "simple.settings.chatstyle.bubbles"), v -> {
            String[] names = {t("simple.settings.chatstyle.bubbles"), t("simple.settings.chatstyle.lines")};
            new AlertDialog.Builder(this).setTitle(t("simple.settings.chatstyle"))
                    .setItems(names, (d, which) -> {
                        prefs().edit().putString("chatstyle", which == 1 ? "lines" : "").apply();
                        show(Screen.SETTINGS);
                    }).show();
        });
        String look = prefs().getString("theme", "");
        button(general, t("simple.settings.theme") + ": " + t(look.equals("light") ? "simple.settings.theme.light"
                : look.equals("dark") ? "simple.settings.theme.dark" : "simple.settings.language.system"), v -> {
            String[] names = {t("simple.settings.language.system"), t("simple.settings.theme.light"), t("simple.settings.theme.dark")};
            new AlertDialog.Builder(this).setTitle(t("simple.settings.theme"))
                    .setItems(names, (d, which) -> {
                        prefs().edit().putString("theme", which == 1 ? "light" : which == 2 ? "dark" : "").apply();
                        recreate();
                    }).show();
        });
        LinearLayout network = section(page);
        button(network, t("simple.offers.title"), v -> show(Screen.OFFERS));
        android.widget.Switch bridge = check(network, t("simple.settings.bridge"));
        android.widget.Switch background = check(network, t("simple.settings.background"));
        hint(network, t("simple.settings.background.hint"));
        android.os.PowerManager power = (android.os.PowerManager) getSystemService(POWER_SERVICE);
        if (power != null && !power.isIgnoringBatteryOptimizations(getPackageName())) {
            button(network, t("simple.settings.battery"), v -> {
                try {
                    startActivity(new Intent(android.provider.Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS));
                } catch (RuntimeException e) {
                    startActivity(new Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            Uri.parse("package:" + getPackageName())));
                }
            });
            hint(network, t("simple.settings.battery.hint"));
        }
        android.widget.Switch guard = check(network, t("simple.settings.guard"));
        hint(network, t("simple.settings.guard.hint"));
        guard.setChecked(prefs().getBoolean("guard", true));
        guard.setOnCheckedChangeListener((b, on) -> {
            prefs().edit().putBoolean("guard", on).apply();
            if (!on) SimpleHost.get().setBatteryPaused(false);
        });
        android.widget.Switch wifiOnly = check(network, t("simple.settings.wifi"));
        hint(network, t("simple.settings.wifi.hint"));
        wifiOnly.setChecked(prefs().getBoolean("wifi_only", false));
        wifiOnly.setOnCheckedChangeListener((b, on) -> prefs().edit().putBoolean("wifi_only", on).apply());
        android.widget.Switch awake = check(network, t("simple.settings.awake"));
        hint(network, t("simple.settings.awake.hint"));
        awake.setChecked(prefs().getBoolean("awake", false));
        awake.setOnCheckedChangeListener((b, on) -> prefs().edit().putBoolean("awake", on).apply());
        LinearLayout profile = section(page);
        text(profile, t("simple.settings.nick"));
        EditText nick = field(profile, t("simple.settings.nick"), false);
        hint(profile, t("simple.settings.nick.hint"));
        style(button(profile, t("simple.dialog.save"), v -> {
            String name = nick.getText().toString().trim();
            ask(() -> SimpleHost.get().ask("nick", name), this::note);
        }), true);
        LinearLayout advanced = section(page);
        Button expert = button(advanced, t("simple.settings.expert"), v -> { });
        hint(advanced, t("simple.settings.expert.hint"));
        hint(page, SimpleText.get(this, "simple.version",
                Collections.singletonMap("version", versionName())));
        setScreen(scroll(page));
        background.setChecked(prefs().getBoolean("background", true));
        ask(() -> SimpleHost.get().ask("home"), answer -> {
            if (answer == null || screen != Screen.SETTINGS) return;
            nick.setText(answer.field("nick"));
            bridge.setChecked("1".equals(answer.field("bridge")));
            final boolean expertOn = "1".equals(answer.field("expert"));
            bridge.setOnCheckedChangeListener((b, on) -> ask(
                    () -> SimpleHost.get().ask("settings", on ? "1" : "0", expertOn ? "1" : "0"),
                    a -> { }));
            expert.setOnClickListener(v -> {
                if (expertOn) {
                    show(Screen.EXPERT);
                    return;
                }
                new AlertDialog.Builder(this)
                        .setMessage(t("simple.expert.confirm"))
                        .setPositiveButton(t("simple.expert.on"), (d, w) -> ask(
                                () -> SimpleHost.get().ask("settings", bridge.isChecked() ? "1" : "0", "1"),
                                a -> show(Screen.EXPERT)))
                        .setNegativeButton(t("simple.expert.cancel"), null)
                        .show();
            });
            background.setOnCheckedChangeListener((b, on) -> {
                try {
                    if (on) SimpleService.start(this); else SimpleService.stop(this);
                    prefs().edit().putBoolean("background", on).apply();
                } catch (RuntimeException failure) {
                    b.setChecked(!on);
                    new AlertDialog.Builder(this).setMessage(t("simple.settings.background.failed"))
                            .setPositiveButton(t("simple.dialog.back"), null).show();
                }
            });
        });
    }

    /** The expert door (IM-Clients: simple mode): the raw state and the commands of the control channel. */
    private void expert() {
        LinearLayout page = page();
        title(page, t("simple.settings.expert"));
        hint(page, t("expert.intro"));
        compact = true;

        LinearLayout status = tile(page, "expert.state.title", "expert.state.hint");
        TextView state = text(status, "");
        state.setTypeface(android.graphics.Typeface.MONOSPACE);
        state.setTextSize(12);
        state.setTextIsSelectable(true);

        LinearLayout near = tile(page, "expert.neighbours.title", "expert.neighbours.hint");
        TextView network = text(near, "");
        network.setTypeface(android.graphics.Typeface.MONOSPACE);
        network.setTextSize(12);

        nearbySection(tile(page, "expert.nearby.title", "expert.nearby.hint"));

        LinearLayout by = tile(page, "expert.connect.title", "expert.connect.hint");
        EditText connect = field(by, t("expert.connect"), false);
        style(button(by, t("expert.run"), v -> {
            String target = connect.getText().toString().trim();
            ask(() -> SimpleHost.get().ask("connect", target), a -> {
                note(a);
                show(Screen.EXPERT);
            });
        }), true);
        LinearLayout links = new LinearLayout(this);
        links.setOrientation(LinearLayout.VERTICAL);
        by.addView(links);

        publicSection(tile(page));
        dyndnsSection(tile(page));
        servicesSection(tile(page));
        LinearLayout apps = tile(page, "expert.apps.title", "expert.apps.hint");
        EditText dial = field(apps, t("expert.dial"), false);
        button(apps, t("expert.run"), v -> {
            String[] parts = dial.getText().toString().trim().split("\\s+");
            if (parts.length != 3) return;
            ask(() -> SimpleHost.get().ask("dial", parts[0], parts[1], parts[2]), this::note);
        });
        socksSection(tile(page));
        updateSection(tile(page));
        ownerSection(tile(page));

        LinearLayout limitsTile = tile(page, "expert.limits.title", "expert.limits.hint");
        TextView limitsInfo = text(limitsTile, "");
        EditText limits = field(limitsTile, "16 32 16384 0", false);
        button(limitsTile, t("expert.save"), v -> {
            String[] n = limits.getText().toString().trim().split("\\s+");
            if (n.length != 4) return;
            ask(() -> SimpleHost.get().ask("set-limits", n[0], n[1], n[2], n[3]), this::note);
        });
        button(limitsTile, t("expert.defaults"), v -> ask(() -> SimpleHost.get().ask("limits-reset"), a -> {
            note(a);
            show(Screen.EXPERT);
        }));

        logSection(tile(page));
        compact = false;
        button(page, t("simple.expert.off"), v -> show(Screen.SETTINGS));
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("home"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            StringBuilder out = new StringBuilder();
            for (String key : new String[]{"status", "address", "relay", "bridge", "expert", "backup"}) {
                out.append(key).append(": ").append(answer.field(key)).append('\n');
            }
            state.setText(out.toString());
        });
        ask(() -> SimpleHost.get().ask("limits"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            String[] now = answer.line("limits");
            String[] def = answer.line("defaults");
            if (now == null || def == null || now.length < 5 || def.length < 5) return;
            limits.setText(now[1] + " " + now[2] + " " + now[3] + " " + now[4]);
            limitsInfo.setText(SimpleText.get(this, "expert.limits", Collections.singletonMap("defaults", def[1] + " " + def[2] + " " + def[3] + " " + def[4])));
        });
        ask(() -> SimpleHost.get().ask("links"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            boolean heading = true;
            for (String[] line : answer.lines) {
                if (line.length < 3 || !line[0].equals("link")) continue;
                if (heading) {
                    fieldHeading(links, t("expert.links"));
                    heading = false;
                }
                final String target = line[1];
                LinearLayout row = new LinearLayout(this);
                row.setGravity(Gravity.CENTER_VERTICAL);
                android.widget.Switch on = new android.widget.Switch(this);
                on.setText(target);
                on.setTextColor(ink());
                on.setTextSize(14);
                on.setTypeface(android.graphics.Typeface.MONOSPACE);
                on.setChecked(line[2].equals("1"));
                on.setOnCheckedChangeListener((b, enabled) -> ask(
                        () -> SimpleHost.get().ask("link-enable", target, enabled ? "1" : "0"), a -> {
                            if (a == null || !a.ok) b.setChecked(!enabled);
                        }));
                row.addView(on, new LinearLayout.LayoutParams(0, -2, 1));
                TextView remove = new TextView(this);
                remove.setText(t("simple.contact.remove"));
                remove.setTextColor(Color.parseColor("#D64545"));
                remove.setPadding(dp(12), dp(10), dp(4), dp(10));
                remove.setOnClickListener(v -> ask(() -> SimpleHost.get().ask("unlink", target), a -> {
                    note(a);
                    show(Screen.EXPERT);
                }));
                row.addView(remove, new LinearLayout.LayoutParams(-2, -2));
                links.addView(row, new LinearLayout.LayoutParams(-1, -2));
            }
        });
        ask(() -> SimpleHost.get().ask("network"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            StringBuilder out = new StringBuilder();
            for (String[] line : answer.lines) {
                if (line.length >= 3 && line[0].equals("neighbour")) out.append(line[1]).append("  ").append(line.length >= 4 ? line[3] + " " : "").append(line[2]).append(line.length >= 5 && !line[4].isEmpty() ? " v" + line[4] : "").append('\n');
            }
            out.append(t("expert.routes")).append(": ").append(answer.field("routes"));
            boolean first = true;
            for (String[] line : answer.lines) {
                if (line.length >= 4 && line[0].equals("gateway")) {
                    if (first) out.append("\n").append(t("expert.gateways"));
                    first = false;
                    out.append("\n").append(line[1]).append("  ").append(line[2]).append("  ").append(t(line[3].equals("1") ? "expert.gateway.yes" : "expert.gateway.no"));
                }
            }
            network.setText(out.toString());
        });
    }

    /** Direct links without a router: one switch, and why a carrier is not running. */
    private void nearbySection(LinearLayout tile) {
        android.widget.Switch on = check(tile, t("expert.nearby.switch"));
        on.setChecked(Nearby.enabled(this));
        TextView status = text(tile, "");
        status.setTextSize(12);
        Runnable refresh = () -> {
            Nearby nearby = Nearby.get(this);
            status.setText("Wi-Fi Aware: " + t("expert.nearby." + nearby.awareStatus())
                    + "\nBluetooth: " + t("expert.nearby." + nearby.bleStatus()));
        };
        refresh.run();
        on.setOnCheckedChangeListener((b, enabled) -> {
            if (enabled && android.os.Build.VERSION.SDK_INT >= 23) {
                String[] missing = Nearby.missing(this);
                if (missing.length > 0) requestPermissions(missing, 8);
            }
            Nearby.setEnabled(this, enabled);
            status.postDelayed(refresh, 1500);
        });
    }

    @Override
    public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        // The carriers start again with the permissions they now have.
        if (code == 8) Nearby.get(this).apply(SimpleHost.get().running());
    }

    /** True while the tiles of the expert page are built: their headings are smaller. */
    private boolean compact;

    private LinearLayout tile(LinearLayout page) {
        return section(page);
    }

    /** A tile with a heading and a plain description of what it does. */
    private LinearLayout tile(LinearLayout page, String heading, String about) {
        LinearLayout card = section(page);
        title(card, t(heading));
        hint(card, t(about));
        return card;
    }

    /** The dynamic DNS update address (expert): a name that follows this device's public address. */
    private void dyndnsSection(LinearLayout page) {
        title(page, t("expert.dyndns.title"));
        hint(page, t("expert.dyndns.hint"));
        EditText url = field(page, t("expert.dyndns.url"), false);
        url.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        TextView result = text(page, "");
        result.setTextColor(muted());
        long at = prefs().getLong("dyndns_at", 0);
        if (at == 0) {
            result.setText(t("expert.dyndns.none"));
        } else {
            java.util.Map<String, String> when = java.util.Collections.singletonMap("time",
                    java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.SHORT, java.text.DateFormat.SHORT)
                            .format(new java.util.Date(at)));
            result.setText(SimpleText.get(this, prefs().getBoolean("dyndns_ok", false)
                    ? "expert.dyndns.ok" : "expert.dyndns.fail", when));
        }
        style(button(page, t("simple.dialog.save"), v -> {
            String address = url.getText().toString().trim();
            ask(() -> {
                SimpleHost.Answer saved = SimpleHost.get().ask("dyndns-set", address);
                if (saved != null && saved.ok && !address.isEmpty()) DynDns.update(this);
                return saved;
            }, answer -> {
                note(answer);
                if (screen == Screen.EXPERT) expert();
            });
        }), true);
        ask(() -> SimpleHost.get().ask("dyndns"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            url.setText(answer.field("dyndns"));
        });
    }

    /** The public address that is listed on the air so that far nodes find it (expert). */
    private void publicSection(LinearLayout page) {
        title(page, t("expert.public.title"));
        hint(page, t("expert.public.hint"));
        hint(page, t("expert.public.several"));
        EditText where = field(page, t("expert.public.field"), false);
        where.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        TextView reach = text(page, "");
        reach.setTextColor(muted());
        style(button(page, t("simple.dialog.save"), v -> {
            String address = where.getText().toString().trim();
            ask(() -> SimpleHost.get().ask("public-set", address), this::note);
        }), true);
        ask(() -> SimpleHost.get().ask("public"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            where.setText(answer.field("public"));
            String state = answer.field("state");
            reach.setText(t("open".equals(state) ? "expert.public.open"
                    : "closed".equals(state) ? "expert.public.closed" : "expert.public.unknown"));
        });
    }

    /** The last events, newest first (expert). */
    private void logSection(LinearLayout page) {
        title(page, t("expert.log.title"));
        button(page, t("expert.log.clear"), v -> ask(() -> SimpleHost.get().ask("log-clear"),
                a -> show(Screen.EXPERT)));
        TextView lines = text(page, "");
        lines.setTextColor(muted());
        lines.setTypeface(android.graphics.Typeface.MONOSPACE);
        ask(() -> SimpleHost.get().ask("log"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            StringBuilder all = new StringBuilder();
            for (String[] l : answer.lines) {
                if (l.length == 2 && "line".equals(l[0])) all.insert(0, l[1] + "\n");
            }
            lines.setText(all.length() == 0 ? t("expert.log.empty") : all.toString().trim());
        });
    }

    /** Signed updates of this program from neighbours (expert): automatic or reported only. */
    private void updateSection(LinearLayout page) {
        title(page, t("expert.update.title"));
        hint(page, t("expert.update.hint"));
        android.widget.Switch autoBox = check(page, t("expert.update.auto"));
        TextView updateState = text(page, "");
        updateState.setTextColor(muted());
        Button fetchNow = button(page, t("expert.update.approve"), v ->
                ask(() -> SimpleHost.get().ask("update-approve"), this::note));
        style(fetchNow, true);
        fetchNow.setVisibility(View.GONE);
        Button installNow = button(page, t("expert.update.install"), v -> {
            String file = (String) v.getTag();
            if (file != null && !file.isEmpty()) installPackage(file);
        });
        style(installNow, true);
        installNow.setVisibility(View.GONE);
        ask(() -> SimpleHost.get().ask("update"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            autoBox.setChecked("1".equals(answer.field("auto")));
            autoBox.setOnCheckedChangeListener((b, on) ->
                    ask(() -> SimpleHost.get().ask("update-set", on ? "on" : "off"), this::note));
            String updateKind = answer.field("state");
            String line = t("expert.update." + updateKind);
            boolean selfUpdating = "1".equals(answer.field("full"));
            autoBox.setVisibility(selfUpdating ? View.VISIBLE : View.GONE);
            if ("available".equals(updateKind) || "notice".equals(updateKind)) line += " " + answer.field("newer");
            else if ("ready".equals(updateKind)) line += " " + answer.field("file");
            else if ("idle".equals(updateKind)) line += " " + answer.field("running");
            StringBuilder carried = new StringBuilder();
            for (String[] l : answer.lines) {
                if (l.length == 2 && "carry".equals(l[0])) carried.append(' ').append(l[1]).append(';');
            }
            if (carried.length() > 0) line += "\n" + t("expert.update.carrying") + carried;
            updateState.setText(line);
            fetchNow.setVisibility("available".equals(updateKind) ? View.VISIBLE : View.GONE);
            installNow.setTag(answer.field("file"));
            installNow.setVisibility("ready".equals(updateKind) ? View.VISIBLE : View.GONE);
        });
    }

    /** The update secret of the owner and the authorization of firmware for the owner's relays. */
    private void ownerSection(LinearLayout page) {
        title(page, t("expert.owner.title"));
        hint(page, t("expert.owner.hint"));
        TextView state = text(page, t("expert.owner.none"));
        state.setTextColor(muted());
        EditText secret = field(page, t("expert.owner.import"), false);
        Runnable refresh = () -> ask(() -> SimpleHost.get().ask("owner-secret"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            String fp = answer.field("fingerprint");
            state.setText(fp == null || fp.isEmpty() ? t("expert.owner.none") : t("expert.owner.secret") + " " + fp);
        });
        refresh.run();
        // A stored secret is replaced only after a second press of the same button.
        final boolean[] making = {false};
        style(button(page, t("expert.owner.generate"), v -> {
            final boolean replace = making[0];
            ask(() -> replace ? SimpleHost.get().ask("owner-secret-new", "replace")
                    : SimpleHost.get().ask("owner-secret-new"), answer -> {
                making[0] = answer != null && !answer.ok && "expert.owner.exists.new".equals(answer.key);
                note(answer);
                refresh.run();
            });
        }), true);
        final String[] replacing = {""};
        style(button(page, t("expert.owner.import"), v -> {
            String hex = secret.getText().toString().trim();
            final boolean replace = hex.equals(replacing[0]);
            ask(() -> replace ? SimpleHost.get().ask("owner-secret-import", hex, "replace")
                    : SimpleHost.get().ask("owner-secret-import", hex), answer -> {
                if (answer != null && !answer.ok && "expert.owner.exists".equals(answer.key)) {
                    replacing[0] = hex;
                } else {
                    replacing[0] = "";
                    secret.setText("");
                }
                note(answer);
                refresh.run();
            });
        }), false);
        style(button(page, t("expert.owner.reveal"), v ->
                ask(() -> SimpleHost.get().ask("owner-secret-reveal"), answer -> {
                    if (answer == null) return;
                    String hex = answer.field("secret");
                    state.setText(t("expert.owner.reveal") + ": " + hex + "\n" + t("expert.owner.tapcopy"));
                    state.setTextIsSelectable(false);
                    state.setOnClickListener(x -> {
                        copy(hex);
                        android.widget.Toast.makeText(this, t("expert.owner.copied"),
                                android.widget.Toast.LENGTH_SHORT).show();
                    });
                })), false);
        EditText file = field(page, t("expert.owner.file"), false);
        ownerFile = file;
        style(button(page, t("expert.owner.choose"), v -> {
            Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            pick.addCategory(Intent.CATEGORY_OPENABLE);
            pick.setType("*/*");
            startActivityForResult(pick, OWNER_FILE);
        }), false);
        java.util.List<String> chips = new java.util.ArrayList<>();
        java.util.List<String> boards = new java.util.ArrayList<>();
        java.util.List<String> versions = new java.util.ArrayList<>();
        boards.add(t("expert.owner.board.any"));
        android.widget.Spinner chip = dropdown(page, t("expert.owner.chip"), chips);
        android.widget.Spinner board = dropdown(page, t("expert.owner.board"), boards);
        android.widget.Spinner version = dropdown(page, t("expert.owner.version"), versions);
        ask(() -> SimpleHost.get().ask("owner-options"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            for (String[] l : answer.lines) {
                if (l.length >= 2 && l[0].equals("target")) chips.add(l[1]);
                if (l.length >= 2 && l[0].equals("version")) versions.add(l[1]);
            }
            ((android.widget.BaseAdapter) chip.getAdapter()).notifyDataSetChanged();
            ((android.widget.BaseAdapter) version.getAdapter()).notifyDataSetChanged();
        });
        style(button(page, t("expert.owner.authorize"), v -> {
            if (chip.getSelectedItem() == null || version.getSelectedItem() == null) return;
            String path = file.getText().toString().trim();
            String target = chip.getSelectedItem().toString();
            String model = String.valueOf(board.getSelectedItemPosition());
            String number = version.getSelectedItem().toString();
            ask(() -> SimpleHost.get().ask("owner-authorize", path, target, model, number), this::note);
        }), true);
    }

    /** A drop-down list with a small heading above it. */
    private android.widget.Spinner dropdown(LinearLayout page, String heading, java.util.List<String> items) {
        fieldHeading(page, heading);
        android.widget.Spinner box = new android.widget.Spinner(this);
        box.setBackground(rounded(card(), line(), 12));
        box.setPadding(dp(8), dp(4), dp(8), dp(4));
        box.setAdapter(new android.widget.ArrayAdapter<String>(this,
                android.R.layout.simple_spinner_dropdown_item, items) {
            @Override public View getView(int position, View view, ViewGroup parent) {
                View row = super.getView(position, view, parent);
                if (row instanceof TextView) ((TextView) row).setTextColor(ink());
                return row;
            }
        });
        page.addView(box, new LinearLayout.LayoutParams(-1, dp(48)));
        return box;
    }

    private static final String INSTALL_RESULT = "com.kutlusoy.indiemesh.INSTALL_RESULT";

    /** Hands a verified package to the system installer, which asks the owner before it installs. */
    private void installPackage(String path) {
        android.content.pm.PackageInstaller installer = getPackageManager().getPackageInstaller();
        android.content.BroadcastReceiver outcome = new android.content.BroadcastReceiver() {
            @Override public void onReceive(android.content.Context context, Intent result) {
                int status = result.getIntExtra(android.content.pm.PackageInstaller.EXTRA_STATUS, -1);
                if (status == android.content.pm.PackageInstaller.STATUS_PENDING_USER_ACTION) {
                    Intent confirm = result.getParcelableExtra(Intent.EXTRA_INTENT);
                    if (confirm != null) startActivity(confirm);
                    return;
                }
                try {
                    unregisterReceiver(this);
                } catch (IllegalArgumentException ignored) {
                }
                if (status != android.content.pm.PackageInstaller.STATUS_SUCCESS) {
                    android.widget.Toast.makeText(SimpleActivity.this, t("simple.bridge.failed"),
                            android.widget.Toast.LENGTH_LONG).show();
                }
            }
        };
        try {
            int sessionId = installer.createSession(new android.content.pm.PackageInstaller.SessionParams(
                    android.content.pm.PackageInstaller.SessionParams.MODE_FULL_INSTALL));
            try (android.content.pm.PackageInstaller.Session session = installer.openSession(sessionId);
                 java.io.InputStream in = new java.io.FileInputStream(path);
                 java.io.OutputStream out = session.openWrite("indiemesh", 0, -1)) {
                byte[] buffer = new byte[65536];
                int count;
                while ((count = in.read(buffer)) > 0) out.write(buffer, 0, count);
                session.fsync(out);
                registerReceiver(outcome, new android.content.IntentFilter(INSTALL_RESULT),
                        android.content.Context.RECEIVER_NOT_EXPORTED);
                PendingIntent done = PendingIntent.getBroadcast(this, sessionId,
                        new Intent(INSTALL_RESULT).setPackage(getPackageName()),
                        PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
                session.commit(done.getIntentSender());
            }
        } catch (java.io.IOException | RuntimeException e) {
            android.widget.Toast.makeText(this, t("simple.bridge.failed"), android.widget.Toast.LENGTH_LONG).show();
        }
    }

    /** The proxy port for other programs (expert). */
    private void socksSection(LinearLayout page) {
        title(page, t("expert.socks.title"));
        hint(page, t("expert.socks.hint"));
        EditText port = field(page, t("expert.socks.port"), false);
        port.setInputType(InputType.TYPE_CLASS_NUMBER);
        style(button(page, t("simple.dialog.save"), v -> {
            String number = port.getText().toString().trim();
            ask(() -> SimpleHost.get().ask("socks-set", number.isEmpty() ? "0" : number), this::note);
        }), true);
        ask(() -> SimpleHost.get().ask("socks"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            port.setText(answer.field("socks"));
        });
    }

    /** The saved list of local programs offered on the mesh (expert): rows, a form, on and off. */
    private void servicesSection(LinearLayout page) {
        title(page, t("expert.svc.title"));
        hint(page, t("expert.svc.hint"));
        LinearLayout rows = new LinearLayout(this);
        rows.setOrientation(LinearLayout.VERTICAL);
        page.addView(rows, new LinearLayout.LayoutParams(-1, -2));
        EditText name = field(page, t("expert.svc.name"), false);
        EditText host = field(page, t("expert.svc.host"), false);
        host.setText("127.0.0.1");
        EditText port = field(page, t("expert.svc.port"), false);
        port.setInputType(InputType.TYPE_CLASS_NUMBER);
        EditText mesh = field(page, t("expert.svc.mesh"), false);
        final boolean[] everyone = {false};
        final String[] editing = {""};
        Button access = button(page, t("expert.svc.contacts"), v -> { });
        access.setOnClickListener(v -> {
            everyone[0] = !everyone[0];
            access.setText(t(everyone[0] ? "expert.svc.everyone" : "expert.svc.contacts"));
        });
        Runnable[] load = new Runnable[1];
        style(button(page, t("simple.dialog.save"), v -> {
            String shown = escape(name.getText().toString().trim());
            String address = host.getText().toString().trim();
            String number = port.getText().toString().trim();
            String key = mesh.getText().toString().trim();
            String old = editing[0];
            boolean all = everyone[0];
            ask(() -> SimpleHost.get().ask("service-save", old, shown, address, number, key, all ? "everyone" : "contacts"), a -> {
                note(a);
                if (a != null && a.ok) {
                    editing[0] = key;
                    load[0].run();
                }
            });
        }), true);
        button(page, t("expert.svc.add"), v -> {
            editing[0] = "";
            name.setText("");
            host.setText("127.0.0.1");
            port.setText("");
            mesh.setText("");
            everyone[0] = false;
            access.setText(t("expert.svc.contacts"));
        });
        load[0] = () -> ask(() -> SimpleHost.get().ask("services"), answer -> {
            if (answer == null || screen != Screen.EXPERT) return;
            rows.removeAllViews();
            int count = 0;
            for (String[] s : answer.lines) {
                if (s.length < 7 || !s[0].equals("service")) continue;
                count++;
                final String key = s[1];
                final boolean on = s[6].equals("1");
                LinearLayout cell = new LinearLayout(this);
                cell.setOrientation(LinearLayout.VERTICAL);
                cell.setPadding(dp(16), dp(12), dp(16), dp(12));
                cell.setBackground(rounded(card(), line(), 20));
                TextView head = new TextView(this);
                head.setTextSize(16);
                head.setTypeface(null, android.graphics.Typeface.BOLD);
                head.setTextColor(ink());
                head.setText(unescape(s[2]) + (on ? "" : "  (off)"));
                cell.addView(head);
                TextView detail = new TextView(this);
                detail.setTextSize(13);
                detail.setTextColor(muted());
                detail.setText(s[3] + ":" + s[4] + "  " + key + "  " + t(s[5].equals("1") ? "expert.svc.everyone" : "expert.svc.contacts"));
                cell.addView(detail);
                LinearLayout buttons = new LinearLayout(this);
                Button toggle = button(buttons, t(on ? "expert.svc.off" : "expert.svc.on"), v -> ask(
                        () -> SimpleHost.get().ask("service-enable", key, on ? "0" : "1"), a -> load[0].run()));
                toggle.setLayoutParams(new LinearLayout.LayoutParams(0, -2, 1));
                Button drop = button(buttons, t("expert.svc.remove"), v -> ask(
                        () -> SimpleHost.get().ask("service-remove", key), a -> load[0].run()));
                drop.setLayoutParams(new LinearLayout.LayoutParams(0, -2, 1));
                cell.addView(buttons);
                cell.setOnClickListener(v -> {
                    editing[0] = key;
                    name.setText(unescape(s[2]));
                    host.setText(s[3]);
                    port.setText(s[4]);
                    mesh.setText(key);
                    everyone[0] = s[5].equals("1");
                    access.setText(t(everyone[0] ? "expert.svc.everyone" : "expert.svc.contacts"));
                });
                LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
                params.setMargins(0, 0, 0, dp(8));
                rows.addView(cell, params);
            }
            if (count == 0) text(rows, t("expert.svc.empty"));
        });
        load[0].run();
    }

    /** A muted small line under a control. */
    private TextView hint(LinearLayout page, String text) {
        TextView view = text(page, text);
        view.setTextSize(13);
        view.setTextColor(muted());
        return view;
    }

    /** A rounded card that groups related controls. */
    private LinearLayout section(LinearLayout page) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(14), dp(8), dp(14), dp(10));
        card.setBackground(rounded(card(), line(), 14));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(12);
        page.addView(card, params);
        return card;
    }

    /** A switch with its explanation under it; the state is set by the caller, then the listener. */
    private android.widget.Switch toggle(LinearLayout page, String label, String explanation) {
        android.widget.Switch item = new android.widget.Switch(this);
        item.setText(label);
        item.setTextColor(ink());
        item.setTextSize(16);
        item.setPadding(0, dp(6), 0, dp(2));
        page.addView(item, new LinearLayout.LayoutParams(-1, -2));
        if (!explanation.isEmpty()) hint(page, explanation);
        return item;
    }

    /** What this device does for others, each as a switch with a plain explanation. */
    private void offers() {
        LinearLayout page = page();
        title(page, t("simple.offers.title"));
        hint(page, t("simple.offers.intro"));
        LinearLayout relayTile = section(page);
        android.widget.Switch relay = toggle(relayTile, t("simple.settings.relay"), t("simple.settings.relay.hint"));
        LinearLayout internetTile = section(page);
        android.widget.Switch internet = toggle(internetTile, t("simple.offers.internet"), t("simple.offers.internet.hint"));
        LinearLayout proxyTile = section(page);
        android.widget.Switch proxy = toggle(proxyTile, t("simple.offers.proxy"), t("simple.offers.proxy.hint"));
        LinearLayout programs = section(page);
        text(programs, t("simple.offers.programs"));
        hint(programs, t("simple.offers.programs.hint"));
        LinearLayout rows = new LinearLayout(this);
        rows.setOrientation(LinearLayout.VERTICAL);
        programs.addView(rows, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout note = section(page);
        hint(note, t("simple.offers.pc"));
        internetTile.setVisibility(View.GONE);
        proxyTile.setVisibility(View.GONE);
        programs.setVisibility(View.GONE);
        setScreen(scroll(page));
        ask(() -> SimpleHost.get().ask("home"), answer -> {
            if (answer == null || screen != Screen.OFFERS) return;
            relay.setChecked("1".equals(answer.field("relay")));
            relay.setOnCheckedChangeListener((b, on) ->
                    ask(() -> SimpleHost.get().ask("relay", on ? "1" : "0"), a -> { }));
        });
        ask(() -> SimpleHost.get().ask("gateway-offer"), answer -> {
            if (answer == null || screen != Screen.OFFERS) return;
            for (String[] line : answer.lines) {
                if (line.length < 3 || !line[0].equals("gateway-offer") || !line[2].equals("1")) continue;
                note.setVisibility(View.GONE);
                internetTile.setVisibility(View.VISIBLE);
                proxyTile.setVisibility(View.VISIBLE);
                ask(() -> SimpleHost.get().ask("socks"), port -> {
                    if (port == null || screen != Screen.OFFERS) return;
                    proxy.setChecked(!"0".equals(port.field("socks")));
                    proxy.setOnCheckedChangeListener((b, on) ->
                            ask(() -> SimpleHost.get().ask("socks-set", on ? "1080" : "0"), a -> {
                                if (a == null || !a.ok) b.setChecked(!on);
                            }));
                });
                programs.setVisibility(View.VISIBLE);
                internet.setChecked(line[1].equals("1"));
                internet.setOnCheckedChangeListener((b, on) ->
                        ask(() -> SimpleHost.get().ask("gateway-offer-set", on ? "1" : "0"), a -> { }));
                ask(() -> SimpleHost.get().ask("services"), list -> {
                    if (list == null || screen != Screen.OFFERS) return;
                    int count = 0;
                    for (String[] s : list.lines) {
                        if (s.length < 7 || !s[0].equals("service")) continue;
                        count++;
                        final String key = s[1];
                        String who = t(s[5].equals("1") ? "simple.offers.everyone" : "simple.offers.contacts");
                        android.widget.Switch row = toggle(rows, unescape(s[2]) + " (" + who + ")", "");
                        row.setChecked(s[6].equals("1"));
                        row.setOnCheckedChangeListener((b, on) ->
                                ask(() -> SimpleHost.get().ask("service-enable", key, on ? "1" : "0"), a -> { }));
                    }
                    if (count == 0) hint(rows, t("simple.offers.none"));
                });
            }
        });
    }

    private android.widget.Switch check(LinearLayout page, String label) {
        android.widget.Switch box = new android.widget.Switch(this);
        box.setText(label);
        box.setTextColor(ink());
        box.setTextSize(16);
        box.setPadding(0, dp(6), 0, dp(2));
        page.addView(box, new LinearLayout.LayoutParams(-1, -2));
        return box;
    }

    private String versionName() {
        try {
            return getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (android.content.pm.PackageManager.NameNotFoundException e) {
            return "";
        }
    }
}
