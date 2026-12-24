package com.kutlusoy.indiemesh;

import android.app.Activity;
import android.graphics.Insets;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.FrameLayout;

/** Keeps content clear of the status bar, navigation bar, cutout and keyboard (Android 15 draws edge to edge). */
final class Edge {
    private Edge() { }

    /** Wraps `content` so it sits between the system bars; the bars take the colour `fill`. */
    static View wrap(Activity activity, View content, int fill, boolean lightBars) {
        FrameLayout frame = new FrameLayout(activity);
        frame.setBackgroundColor(fill);
        frame.addView(content, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        frame.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets bars = insets.getInsets(WindowInsets.Type.systemBars()
                    | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
            return WindowInsets.CONSUMED;
        });
        int flags = View.SYSTEM_UI_FLAG_LAYOUT_STABLE;
        if (lightBars) flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        frame.setSystemUiVisibility(flags);
        return frame;
    }
}
