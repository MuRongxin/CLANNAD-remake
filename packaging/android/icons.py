"""Compile Android launcher resources from the shared application artwork."""
from pathlib import Path
import subprocess

from PIL import Image


def compile_icons(source: Path, stage: Path, aapt2: Path) -> Path:
    resources = stage / "launcher-res"

    def resource(name: str) -> Path:
        path = resources / name
        path.parent.mkdir(parents=True, exist_ok=True)
        return path

    with Image.open(source) as image:
        if image.width != image.height:
            raise ValueError(f"Application icon must be square: {source}")
        image = image.convert("RGBA")
        for density, size in (("mdpi", 48), ("hdpi", 72), ("xhdpi", 96),
                              ("xxhdpi", 144), ("xxxhdpi", 192)):
            image.resize((size, size), Image.Resampling.LANCZOS).save(
                resource(f"mipmap-{density}/ic_launcher.png"))
        image.resize((512, 512), Image.Resampling.LANCZOS).save(
            resource("drawable-nodpi/ic_launcher_art.png"))

    # Adaptive layers are 108dp with a 72dp viewport. Keep the supplied
    # artwork inside that viewport instead of magnifying and cropping its text.
    resource("drawable-v26/ic_launcher_foreground.xml").write_text('''\
<inset xmlns:android="http://schemas.android.com/apk/res/android"
    android:drawable="@drawable/ic_launcher_art"
    android:insetLeft="16.666667%" android:insetTop="16.666667%"
    android:insetRight="16.666667%" android:insetBottom="16.666667%"/>
''', encoding="utf-8")
    resource("mipmap-anydpi-v26/ic_launcher.xml").write_text('''\
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@android:color/white"/>
    <foreground android:drawable="@drawable/ic_launcher_foreground"/>
</adaptive-icon>
''', encoding="utf-8")
    compiled = stage / "launcher-res.zip"
    subprocess.run([aapt2, "compile", "--dir", resources, "-o", compiled], check=True)
    return compiled
