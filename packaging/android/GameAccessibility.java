package org.springhill.clannadremake;

import android.os.Bundle;
import android.view.MotionEvent;
import android.view.View;
import android.view.accessibility.AccessibilityManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityNodeProvider;

// The NativeActivity content view has no Java children. Expose its game
// controls as virtual descendants without adding an input-blocking overlay.
final class GameAccessibility extends View.AccessibilityDelegate
        implements AccessibilityManager.AccessibilityStateChangeListener,
                   AccessibilityManager.TouchExplorationStateChangeListener, View.OnHoverListener {
    private static native void state(boolean enabled, boolean exploring);
    private static native void flush(View host);
    private static native AccessibilityNodeInfo node(View host, int id, boolean focus);
    private static native boolean action(View host, int id, int action, Bundle args);
    private static native void hover(View host, int action, float x, float y);

    private final View host;
    private final AccessibilityManager manager;
    private boolean attached;
    private final AccessibilityNodeProvider provider = new AccessibilityNodeProvider() {
        @Override public AccessibilityNodeInfo createAccessibilityNodeInfo(int id) {
            return attached ? node(host, id, false) : null;
        }
        @Override public AccessibilityNodeInfo findFocus(int type) {
            return attached ? node(host, type, true) : null;
        }
        @Override public boolean performAction(int id, int request, Bundle args) {
            return attached && action(host, id, request, args);
        }
    };

    GameAccessibility(View view) {
        host = view;
        manager = view.getContext().getSystemService(AccessibilityManager.class);
        manager.addAccessibilityStateChangeListener(this);
        manager.addTouchExplorationStateChangeListener(this);
        onAccessibilityStateChanged(manager.isEnabled());
    }

    @Override public AccessibilityNodeProvider getAccessibilityNodeProvider(View view) {
        return provider;
    }

    @Override public void onAccessibilityStateChanged(boolean enabled) {
        state(enabled, manager.isTouchExplorationEnabled());
        if (enabled == attached) return;
        attached = enabled;
        host.setAccessibilityDelegate(enabled ? this : null);
        host.setOnHoverListener(enabled ? this : null);
        host.setImportantForAccessibility(enabled ? View.IMPORTANT_FOR_ACCESSIBILITY_YES
                                                : View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
        if (enabled) host.sendAccessibilityEvent(
                android.view.accessibility.AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED);
    }

    @Override public void onTouchExplorationStateChanged(boolean enabled) {
        state(manager.isEnabled(), enabled);
    }

    @Override public boolean onHover(View view, MotionEvent event) {
        if (!attached || !manager.isTouchExplorationEnabled()) return false;
        hover(host, event.getActionMasked(), event.getX(), event.getY());
        return true;
    }

    boolean postUpdate() {
        return host.post(() -> {
            if (attached) flush(host);
        });
    }

    void close() {
        manager.removeAccessibilityStateChangeListener(this);
        manager.removeTouchExplorationStateChangeListener(this);
        onAccessibilityStateChanged(false);
    }
}
