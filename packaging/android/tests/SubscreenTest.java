package org.springhill.clannadremake;

import android.view.Display;

/** Pure routing checks. No Activity, real display or platform services required. */
public final class SubscreenTest {
    private static void expect(boolean condition) {
        if (!condition) throw new AssertionError("Unexpected secondary display routing");
    }

    public static void main(String[] args) {
        int on = Display.STATE_ON;
        expect(!Subscreen.eligible(0, 0, true, on, 0));
        expect(!Subscreen.eligible(2, 2, true, on, 0));
        expect(!Subscreen.eligible(2, 0, false, on, 0));
        expect(!Subscreen.eligible(2, 0, true, Display.STATE_OFF, 0));
        expect(!Subscreen.eligible(2, 0, true, on, Display.FLAG_PRIVATE));
        expect(Subscreen.eligible(2, 0, true, on, Display.FLAG_PRESENTATION));
        expect(Subscreen.eligible(2, 0, true, on, 0));
        expect(Subscreen.frameState(false, true, false, 0, 0) == Subscreen.WAITING);
        expect(Subscreen.frameState(true, false, false, 0, 0) == Subscreen.WAITING);
        expect(Subscreen.frameState(true, true, false, 0, 0) == Subscreen.READING);
        expect(Subscreen.frameState(true, true, true, 0, 0) == Subscreen.WAITING);
        expect(Subscreen.frameState(true, true, true, 3, 2) == Subscreen.WAITING);
        expect(Subscreen.frameState(true, true, true, 3, 3) == Subscreen.CHOICES);
        System.out.println("Android secondary display and choice fallback checks passed.");
    }
}
