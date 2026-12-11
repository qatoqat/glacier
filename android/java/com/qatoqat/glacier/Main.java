package com.qatoqat.glacier;

import android.app.Dialog;
import android.app.NativeActivity;
import android.content.Context;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.EditText;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.spec.GCMParameterSpec;

/** Runs the game (libglacier.so) on the whole screen, with the on-screen keyboard and sign-in page. */
public class Main extends NativeActivity {
    static {
        System.loadLibrary("glacier");
    }

    /** The keyboard took back this many characters, then typed these ("\n": Enter). */
    private static native void typed(int back, String text);

    /** The sign-in check's result: "token:..." or "error:...". */
    private static native void signedIn(String result);

    /** The Back button was pressed. */
    private static native void back();

    private static native void refreshRate(int millihertz);

    /** This app's version name. */
    private static native void version(String name);

    /** The app's memory in KiB: its own without graphics, graphics, and shared with other apps. */
    private static native void memory(int own, int graphics, int shared);

    /** Only in test builds (the "tour" feature). */
    private static native void tour(String what);

    @Override
    protected void onNewIntent(android.content.Intent intent) {
        super.onNewIntent(intent);
        String what = intent.getStringExtra("tour");
        if (what == null) return;
        try {
            tour(what);
        } catch (UnsatisfiedLinkError e) {
            // A normal build.
        }
    }

    /** The key in Android's key store that the saves' key is encrypted with. */
    private static final String KEY = "saves";
    private static final String CIPHER = "AES/GCM/NoPadding";
    private static final int NONCE = 12;

    private byte[] protect(byte[] data) throws GeneralSecurityException, IOException {
        KeyStore store = keyStore();
        if (!store.containsAlias(KEY)) {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            generator.init(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build());
            generator.generateKey();
        }
        Cipher cipher = Cipher.getInstance(CIPHER);
        cipher.init(Cipher.ENCRYPT_MODE, store.getKey(KEY, null));
        byte[] sealed = cipher.doFinal(data);
        return ByteBuffer.allocate(NONCE + sealed.length).put(cipher.getIV()).put(sealed).array();
    }

    private byte[] unprotect(byte[] data) throws GeneralSecurityException, IOException {
        if (data.length < NONCE) throw new GeneralSecurityException("too short");
        Cipher cipher = Cipher.getInstance(CIPHER);
        cipher.init(Cipher.DECRYPT_MODE, keyStore().getKey(KEY, null), new GCMParameterSpec(128, data, 0, NONCE));
        return cipher.doFinal(data, NONCE, data.length - NONCE);
    }

    private static KeyStore keyStore() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        return store;
    }

    /** What the field holds before anything is typed: Backspace takes of it what the game's field had. */
    private static final String BEFORE = " ".repeat(32);

    /** Invisible: what changes in it becomes key presses in the game. */
    private EditText field;
    private String last = BEFORE;
    private boolean emptying;
    /** How far down the selected text field ends, in window pixels. */
    private int fieldAt;
    /** The game asked for the keyboard since the app was last in front. */
    private boolean asked;
    /** The keyboard stays open. */
    private boolean always;
    /** Of the last keyboard, to show that again. */
    private boolean password;
    /** How much of the screen the keyboard covers while open. */
    private int covered;
    /** The window ends where the keyboard was measured to begin. */
    private boolean above;
    /** Once the keyboard is all there: what it still covers then is added to what was measured. */
    private final Runnable settle = () -> {
        WindowInsets insets = getWindow().getDecorView().getRootWindowInsets();
        int over = insets == null ? 0 : insets.getInsets(WindowInsets.Type.ime()).bottom;
        if (covered == 0 || !above || over == 0) return;
        covered += over;
        lift();
    };

    @Override
    protected void onCreate(Bundle state) {
        WindowManager.LayoutParams window = getWindow().getAttributes();
        window.gravity = Gravity.TOP | Gravity.START;
        window.flags |= WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS;
        window.softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING;
        // The fastest the screen does at its present size.
        android.view.Display.Mode now = getDisplay().getMode();
        float fastest = now.getRefreshRate();
        for (android.view.Display.Mode mode : getDisplay().getSupportedModes()) {
            if (mode.getPhysicalWidth() == now.getPhysicalWidth()) fastest = Math.max(fastest, mode.getRefreshRate());
        }
        window.preferredRefreshRate = fastest;
        refreshRate(Math.round(fastest * 1000));
        try {
            version(getPackageManager().getPackageInfo(getPackageName(), 0).versionName);
        } catch (android.content.pm.PackageManager.NameNotFoundException e) {
            // It is this app's own.
        }
        getWindow().setAttributes(window);
        getWindow().setDecorFitsSystemWindows(false);
        super.onCreate(state);
        listenForBack();
        field = new EditText(this) {
            @Override
            public boolean onKeyPreIme(int key, android.view.KeyEvent event) {
                // Android 12; later ones have listenForBack.
                if (key != android.view.KeyEvent.KEYCODE_BACK || !always || android.os.Build.VERSION.SDK_INT >= 33) return super.onKeyPreIme(key, event);
                if (event.getAction() == android.view.KeyEvent.ACTION_UP) back();
                return true;
            }
        };
        field.setAlpha(0);
        field.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable text) {
                changed(text.toString());
            }
        });
        field.setOnEditorActionListener((view, action, event) -> {
            if (event == null || event.getAction() == android.view.KeyEvent.ACTION_DOWN) typed(0, "\n");
            return true;
        });
        addContentView(field, new ViewGroup.LayoutParams(1, 1));
        getWindow().getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            int over = insets.getInsets(WindowInsets.Type.ime()).bottom;
            // Measured once, before the window moves: moved up, the keyboard covers less of it.
            if (!insets.isVisible(WindowInsets.Type.ime())) {
                covered = 0;
            } else if (covered == 0) {
                covered = over;
                view.removeCallbacks(settle);
                view.postDelayed(settle, 500);
            }
            lift();
            return view.onApplyWindowInsets(insets);
        });
    }

    /** What listenForBack registered (an OnBackInvokedCallback, which Android 12 doesn't have). */
    private Object backListener;

    /** The Back button closes the keyboard first, but not one that stays open. */
    private void listenForBack() {
        if (android.os.Build.VERSION.SDK_INT < 33) return;
        android.window.OnBackInvokedDispatcher buttons = getOnBackInvokedDispatcher();
        if (backListener != null) buttons.unregisterOnBackInvokedCallback((android.window.OnBackInvokedCallback) backListener);
        android.window.OnBackInvokedCallback listener = Main::back;
        buttons.registerOnBackInvokedCallback(always ? android.window.OnBackInvokedDispatcher.PRIORITY_OVERLAY : android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, listener);
        backListener = listener;
    }

    @Override
    public void onBackPressed() {
        back();
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused) asked = false;
        WindowInsetsController bars = getWindow().getInsetsController();
        if (focused && bars != null) {
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        }
        // Refused until the system has taken note of the focus.
        if (focused && field != null) field.postDelayed(() -> {
            if (always && hasWindowFocus()) keyboard(true, password, 0);
        }, 400);
        // A keyboard put away before may open itself again when the screen turns on the way back
        // from another app (Android's own does); the game opens it when it is wanted.
        if (focused && field != null && bars != null) for (int later : new int[] {100, 500, 1000}) field.postDelayed(() -> {
            if (!always && !asked && hasWindowFocus()) bars.hide(WindowInsets.Type.ime());
        }, later);
    }

    private void changed(String text) {
        if (emptying) return;
        int same = 0, most = Math.min(last.length(), text.length());
        while (same < most && last.charAt(same) == text.charAt(same)) same++;
        typed(last.codePointCount(same, last.length()), text.substring(same));
        last = text;
        // Not amid a word the keyboard may still change.
        boolean composing = android.view.inputmethod.BaseInputConnection.getComposingSpanStart(field.getText()) >= 0;
        if (!composing && (text.length() > 200 || text.length() < BEFORE.length() / 2)) field.post(this::empty);
    }

    private void empty() {
        emptying = true;
        field.setText(BEFORE);
        Selection.setSelection(field.getText(), BEFORE.length());
        last = BEFORE;
        emptying = false;
    }

    /** The game's shape. */
    private static final float SHAPE = 760f / 480;

    /**
     * Places the window: clear of the camera's notch where the game would reach it, and moved up
     * so that the keyboard leaves the selected text field in sight.
     */
    private void lift() {
        android.view.WindowMetrics screen = getWindowManager().getCurrentWindowMetrics();
        int width = screen.getBounds().width(), height = screen.getBounds().height();
        android.graphics.Insets notch = screen.getWindowInsets().getInsetsIgnoringVisibility(WindowInsets.Type.displayCutout());
        int top = notch.top, sides = Math.max(notch.left, notch.right);
        // Held sideways, a notch is mostly beside the game already.
        if ((width - (height - top) * SHAPE) / 2 >= sides) sides = 0;
        int below = top + fieldAt + height / 40 - (height - covered);
        // A keyboard that stays open leaves the game the rest of the screen instead.
        int y = top - (covered == 0 || always ? 0 : Math.max(0, Math.min(below, covered - 1)));
        int tall = height - top - (always ? covered : 0);
        above = covered > 0 && always;
        int game = (int) Math.ceil((width - 2 * sides) / SHAPE);
        if (covered > 0 && height - top - covered >= game) {
            // Upright there is room for all of it: in the middle of what the keyboard leaves.
            y = top;
            tall = height - top - covered;
            above = true;
        }
        WindowManager.LayoutParams window = getWindow().getAttributes();
        if (window.x != sides || window.y != y || window.width != width - 2 * sides || window.height != tall) {
            window.x = sides;
            window.y = y;
            window.width = width - 2 * sides;
            window.height = tall;
            getWindow().setAttributes(window);
        }
    }

    /** Called by the game: how the screen is held, and whether the keyboard stays open. */
    void arrange(String orientation, boolean keyboardAlways) {
        runOnUiThread(() -> {
            setRequestedOrientation(orientation.equals("upright") ? android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                : orientation.equals("auto") ? android.content.pm.ActivityInfo.SCREEN_ORIENTATION_FULL_USER
                : android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
            always = keyboardAlways;
            listenForBack();
            keyboard(keyboardAlways, false, 0);
            lift();
        });
    }

    @Override
    public void onConfigurationChanged(android.content.res.Configuration now) {
        super.onConfigurationChanged(now);
        // Turned: the keyboard has another height.
        covered = 0;
        lift();
        getWindow().getDecorView().requestApplyInsets();
    }

    /** Called by the game: opens the keyboard for a text field that ends `at` pixels down, or closes it. */
    void keyboard(boolean open, boolean password, int at) {
        runOnUiThread(() -> {
            InputMethodManager keyboards = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (!open) {
                keyboards.hideSoftInputFromWindow(field.getWindowToken(), 0);
                field.clearFocus();
                return;
            }
            fieldAt = at;
            this.password = password;
            // Keyboards neither suggest nor remember what is typed as a password.
            field.setInputType(InputType.TYPE_CLASS_TEXT | (password ? InputType.TYPE_TEXT_VARIATION_PASSWORD : InputType.TYPE_TEXT_VARIATION_NORMAL));
            field.setImeOptions(EditorInfo.IME_ACTION_SEND | EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
            empty();
            asked = true;
            field.requestFocus();
            keyboards.restartInput(field);
            keyboards.showSoftInput(field, 0);
            lift();
        });
    }

    /** Called by the game: measures its memory, which takes a moment, and reports it. */
    void measureMemory() {
        new Thread(() -> {
            android.os.Debug.MemoryInfo info = new android.os.Debug.MemoryInfo();
            android.os.Debug.getMemoryInfo(info);
            int graphics = 0;
            try {
                graphics = Integer.parseInt(info.getMemoryStat("summary.graphics"));
            } catch (NumberFormatException e) {
                // Not told: counted as the app's own.
            }
            int own = info.getTotalPrivateClean() + info.getTotalPrivateDirty() - graphics;
            memory(own, graphics, info.getTotalSharedClean() + info.getTotalSharedDirty());
        }, "memory").start();
    }

    /** Called by the game: opens a web page in the phone's browser. */
    void openLink(String url) {
        if (!url.startsWith("https://") && !url.startsWith("http://")) return;
        runOnUiThread(() -> {
            try {
                startActivity(new android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url)));
            } catch (android.content.ActivityNotFoundException e) {
                android.widget.Toast.makeText(this, "No browser to open " + url, android.widget.Toast.LENGTH_LONG).show();
            }
        });
    }

    /** Called by the game: has the system's installer ask about the downloaded update. */
    void installUpdate() {
        runOnUiThread(() -> {
            android.content.Intent install = new android.content.Intent(android.content.Intent.ACTION_VIEW);
            install.setDataAndType(android.net.Uri.parse("content://" + getPackageName() + ".update/glacier.apk"), Update.TYPE);
            // A task of its own stays when this app is replaced, and offers to open the new one.
            install.addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION | android.content.Intent.FLAG_ACTIVITY_NEW_TASK);
            try {
                startActivity(install);
            } catch (android.content.ActivityNotFoundException e) {
                android.widget.Toast.makeText(this, "No installer for apps", android.widget.Toast.LENGTH_LONG).show();
            }
        });
    }

    /** Called by the game: shows the server's page until its sign-in check is solved or closed. */
    void signIn(String url, String script) {
        runOnUiThread(() -> {
            Handler timer = new Handler(Looper.getMainLooper());
            Dialog dialog = new Dialog(this, android.R.style.Theme_DeviceDefault_NoActionBar);
            WebView page = new WebView(this);
            page.getSettings().setJavaScriptEnabled(true);
            page.getSettings().setDomStorageEnabled(true);
            page.setWebViewClient(new WebViewClient());
            String[] result = {"error:closed"};
            Runnable[] check = new Runnable[1];
            check[0] = () -> page.evaluateJavascript(
                "if (document.readyState !== 'loading' && location.protocol.startsWith('http')) {" + script + "}\nwindow.__glacierCaptcha || ''",
                value -> {
                    if (!dialog.isShowing()) return;
                    String text = "";
                    try {
                        text = new org.json.JSONArray("[" + value + "]").optString(0, "");
                    } catch (org.json.JSONException e) {
                        // Not loaded yet.
                    }
                    if (text.startsWith("token:") || text.startsWith("error:")) {
                        result[0] = text;
                        dialog.dismiss();
                    } else {
                        timer.postDelayed(check[0], 500);
                    }
                });
            dialog.setOnDismissListener(closed -> {
                timer.removeCallbacksAndMessages(null);
                page.destroy();
                signedIn(result[0]);
            });
            dialog.setContentView(page, new ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            dialog.show();
            page.loadUrl(url);
            timer.postDelayed(check[0], 500);
        });
    }
}
