"""Prepare player-owned CLANNAD resources on a PC for the Switch SD card."""
import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path


def required_files():
    here = Path(__file__).resolve().parent
    manifest = here / "original-files.txt"
    if manifest.exists():
        return manifest.read_text(encoding="utf-8").splitlines()
    entries = json.loads((here.parents[1] / "assets/audio/provenance.json").read_text(encoding="utf-8"))
    return sorted({e["source_audio"] for e in entries
                   if e["source_audio"].lower().endswith((".nwa", ".ovk", ".wmv"))})


def prepare(game, dest, required):
    game = game.resolve(strict=True)
    dest = dest.resolve()
    if not game.is_dir() or dest == game or game in dest.parents:
        raise ValueError("请选择原版安装目录，并在该目录之外指定输出位置")
    if dest.exists():
        raise ValueError(f"输出位置已经存在，请指定新的文件夹：{dest}")
    names = {Path(name).name.casefold(): Path(name) for name in required}
    found = {}
    art = []
    for path in game.rglob("*"):
        key = path.name.casefold()
        if path.is_symlink() or not path.is_file():
            continue
        if key in names:
            if key in found:
                raise ValueError(f"找到多份 {path.name}，请选择单份原版游戏目录")
            found[key] = path
        elif path.suffix.lower() == ".g00":
            art.append(path)
    missing = names.keys() - found.keys()
    if missing:
        raise ValueError(f"缺少 {len(missing)} 个原版文件，例如 {min(missing)}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        staging = Path(tmp) / "original"
        for key, relative in names.items():
            target = staging / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            if relative.suffix.lower() == ".wmv":
                subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(found[key]),
                                "-map", "0:a:0", "-vn", "-ac", "2", "-ar", "48000",
                                "-c:a", "pcm_s16le", str(target.with_suffix(".wav"))], check=True)
            else:
                shutil.copyfile(found[key], target)
        for path in art:
            target = staging / "art" / path.relative_to(game)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)
        exe = game / "SiglusEngine_Steam.exe"
        save_dirs = [game / name for name in ("savedata_zh", "SAVEDATA")]
        if exe.is_file() and any((folder / "global.sav").is_file() for folder in save_dirs):
            shutil.copyfile(exe, staging / exe.name)
            for folder in save_dirs:
                if not (folder / "global.sav").is_file():
                    continue
                output = staging / folder.name
                output.mkdir(exist_ok=True)
                for save in folder.iterdir():
                    if save.is_file() and (save.name in ("global.sav", "read.sav")
                            or (save.suffix == ".sav" and len(save.stem) == 4
                                and save.stem.isascii() and save.stem.isdecimal())):
                        shutil.copyfile(save, output / save.name)
            cg = game / "dat" / "mode.cgm"
            if cg.is_file():
                (staging / "dat").mkdir(exist_ok=True)
                shutil.copyfile(cg, staging / "dat" / cg.name)
        staging.rename(dest)
    print(f"原版资源已准备好：{dest}（{len(found)} 个音频源文件，{len(art)} 张原版美术）")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path, nargs="?")
    parser.add_argument("destination", type=Path, nargs="?")
    parser.add_argument("--write-list", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    required = required_files()
    if args.write_list:
        args.write_list.write_text("\n".join(required) + "\n", encoding="utf-8")
    elif args.game and args.destination:
        try:
            prepare(args.game, args.destination, required)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            parser.exit(1, f"{error}\n")
    else:
        parser.error("需要原版游戏安装目录和输出目录")


if __name__ == "__main__":
    main()
