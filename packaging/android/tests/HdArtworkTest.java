package org.springhill.clannadremake;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Host checks cover path validation and preserving split packs when supplementing. */
public final class HdArtworkTest {
    public static void main(String[] args) throws Exception {
        for (String path : new String[] { "CGAK.webp", "april19-21/CGYS10.webp", "日本語/立绘.webp" }) {
            if (!HdArtwork.validPath(path)) throw new AssertionError(path);
        }
        for (String path : new String[] { "", "../a.webp", "/a.webp", "a//b.webp", "a/./b.webp", "a\\b.webp", "a.png", "a\0.webp" }) {
            if (HdArtwork.validPath(path)) throw new AssertionError(path);
        }
        List<String> old = Arrays.asList("content://part-1", "content://part-2");
        List<String> selected = Arrays.asList("content://part-2", "content://part-3");
        if (!HdArtwork.mergeUris(old, selected, true).equals(
            Arrays.asList("content://part-1", "content://part-2", "content://part-3"))) {
            throw new AssertionError("Supplement must preserve and deduplicate existing parts");
        }
        if (!HdArtwork.mergeUris(old, selected, false).equals(selected)) {
            throw new AssertionError("Replacement must drop old parts");
        }
        List<String> maximum = new ArrayList<>();
        for (int i = 0; i < 64; i++) maximum.add("content://" + i);
        if (HdArtwork.mergeUris(maximum, maximum, true).size() != 64) throw new AssertionError("Deduplication");
        try {
            HdArtwork.mergeUris(maximum, selected, true);
            throw new AssertionError("Combined selection must respect the limit");
        } catch (IOException expected) { }
        System.out.println("Android HD path and supplement checks passed.");
    }
}
