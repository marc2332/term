package dev.freyaui.android;

import android.app.NativeActivity;
import android.os.Build;
import android.os.Bundle;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;
import java.util.List;

public final class FreyaActivity extends NativeActivity {
    private int keyboardHeight;
    private long eventReceiver;
    private Runnable unregisterBack;

    public final void setFreyaEventReceiver(long receiver) {
        runOnUiThread(() -> {
            if (!isDestroyed()) {
                eventReceiver = receiver;
                if (receiver != 0) {
                    onKeyboardHeight(receiver, keyboardHeight);
                }
            }
        });
    }

    private static native void onKeyboardHeight(long receiver, int height);
    private static native void onBackRequested(long receiver);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (Build.VERSION.SDK_INT >= 33) {
            unregisterBack = BackDispatcher.register(this, this::dismissImeOrNavigate);
        }

        getWindow().setDecorFitsSystemWindows(false);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING);
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((view, current) -> {
            updateInsets(current);
            return current;
        });
        decor.setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(
                WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
            @Override
            public WindowInsets onProgress(WindowInsets current, List<WindowInsetsAnimation> animations) {
                updateInsets(current);
                return current;
            }
        });
        decor.requestApplyInsets();
        decor.post(() -> {
            View surface = findSurface(decor);
            if (surface != null) {
                surface.setFocusable(true);
                surface.setFocusableInTouchMode(true);
                surface.requestFocus();
            }
        });
    }

    @Override
    protected void onDestroy() {
        eventReceiver = 0;
        if (unregisterBack != null) {
            unregisterBack.run();
        }
        super.onDestroy();
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        dismissImeOrNavigate();
    }

    private void dismissImeOrNavigate() {
        View decor = getWindow().getDecorView();
        WindowInsets current = decor.getRootWindowInsets();
        if (current != null && current.isVisible(WindowInsets.Type.ime())) {
            WindowInsetsController controller = decor.getWindowInsetsController();
            if (controller != null) {
                controller.hide(WindowInsets.Type.ime());
            }
        } else if (eventReceiver != 0) {
            onBackRequested(eventReceiver);
        }
    }

    private void updateInsets(WindowInsets current) {
        int height = current.getInsets(WindowInsets.Type.ime()).bottom;
        if (keyboardHeight != height) {
            keyboardHeight = height;
            if (eventReceiver != 0) {
                onKeyboardHeight(eventReceiver, height);
            }
        }
    }

    private static View findSurface(View view) {
        if (view instanceof SurfaceView) {
            return view;
        }
        if (view instanceof ViewGroup group) {
            for (int index = 0; index < group.getChildCount(); index++) {
                View surface = findSurface(group.getChildAt(index));
                if (surface != null) {
                    return surface;
                }
            }
        }
        return null;
    }

    private static final class BackDispatcher {
        static Runnable register(FreyaActivity activity, Runnable onBack) {
            OnBackInvokedDispatcher dispatcher = activity.getOnBackInvokedDispatcher();
            OnBackInvokedCallback callback = onBack::run;
            dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback);
            return () -> dispatcher.unregisterOnBackInvokedCallback(callback);
        }
    }
}
