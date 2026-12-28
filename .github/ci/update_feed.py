"""Build the public, per-platform update index (v1 + signed v2) from verified GitHub Releases."""
import argparse
import base64
from datetime import datetime, timezone
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import tempfile
from urllib.parse import parse_qs

import expansion_torrent
import release
from mirror_updates import MAX_BYTES, validate, validate_v2_envelope, check_paths

REPO = "MuRongxin/CLANNAD-remake"
# The HTTPS mapping is stable across restarts. The external BitTorrent port is not.
PEER_HINTS_URL = "https://21112-cpod-1y47lgd2lhz4-s1.pod.compshare.cn/peers.json"
MANIFEST_V2_DOMAIN = b"clannad-remake-manifest-v2\n"
GAME = re.compile(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", re.ASCII)
ART = re.compile(r"art-(?:(tomoyo-after|hikari)-)?([24]x)-(\d{8})", re.ASCII)
PATCH = re.compile(r"patch-(v[0-9]+\.[0-9]+\.[0-9]+)-([1-9][0-9]{0,9})")
CONTENT = re.compile(r"content-(main|tomoyo-after|hikari)-r([1-9][0-9]{0,9})")
EXPANSION = re.compile(r"expansion-(tomoyo-after|hikari)-r([1-9][0-9]{0,9})")


def api(path, *args):
    return subprocess.check_output(["gh", "api", "repos/" + REPO + "/" + path, *args])


def summaries(body):
    """Only plain-text bullets from the changelog, never the generated download table."""
    lines = []
    inside = False
    for line in body.splitlines():
        if re.match(r"^#{1,6}\s", line):
            if inside:
                break
            inside = line.lstrip("# ").strip() in ("更新内容", "更新日志", "本次更新")
        elif inside and line.startswith(("- ", "* ")):
            item = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", line[2:])
            item = " ".join(item.replace("**", "").replace("`", "").split())
            if item:
                lines.append(item[:180])
    return lines[:8]


def packages(row, checksum_file):
    tag = row["tag_name"]
    assets = {a["name"]: a for a in row["assets"]}
    if len(assets) != len(row["assets"]) or any(
        a["state"] != "uploaded" or a["size"] <= 0 or name.startswith(release.STAGED)
        for name, a in assets.items()
    ):
        raise ValueError(f"{tag}: incomplete release")
    sums = assets.get(checksum_file)
    if not sums or sums["size"] > 128 * 1024:
        raise ValueError(f"{tag}: missing or oversized checksum list")
    data = api(f"releases/assets/{int(sums['id'])}", "-H", "Accept: application/octet-stream")
    if sums["digest"] != "sha256:" + sha256(data).hexdigest():
        raise ValueError(f"{tag}: checksum list changed during refresh")
    hashes = release.parse_checksums(data.decode("utf-8"))
    for name in assets.keys() - hashes.keys():
        if name.startswith(f"clannad-remake-{tag}-"):
            raise ValueError(f"{tag}: missing checksum for {name}")
    for name, digest in hashes.items():
        if name not in assets or assets[name]["digest"] != "sha256:" + digest:
            raise ValueError(f"{tag}: missing or mismatched {name}")
    return {name: assets[name]["size"] for name in hashes}


def with_peer_hints(source):
    """Supply discovery for real torrents only, preserving per-swarm overrides."""
    if not source or source.get("peer_hints_url"):
        return source
    return dict(source, peer_hints_url=PEER_HINTS_URL)


def expansion_source(row, files, name, configured):
    """Bind the signed download to the torrent shipped alongside this exact ZIP."""
    assets = {a["name"]: a for a in row["assets"]}
    seed = name + ".torrent"
    if seed not in assets:
        return with_peer_hints(configured)
    if seed not in files or files[seed] > 128 * 1024:
        raise ValueError(f"{seed}: missing checksum or oversized torrent")
    asset = assets[seed]
    raw = api(f"releases/assets/{int(asset['id'])}", "-H", "Accept: application/octet-stream")
    if len(raw) != files[seed] or asset["digest"] != "sha256:" + sha256(raw).hexdigest():
        raise ValueError(f"{seed}: torrent changed during refresh")
    source = expansion_torrent.source(name, files[name], assets[name]["digest"][7:], raw)
    if configured:
        # A release can supply just discovery hints. Never let a stale manual
        # descriptor redirect a signed ZIP to another swarm.
        magnet = configured.get("magnet", source["magnet"])
        targets = parse_qs(magnet.removeprefix("magnet:?")).get("xt", [])
        hashes = [xt[9:].lower() for xt in targets if xt.startswith("urn:btih:")]
        if (not magnet.startswith("magnet:?") or hashes != [source["infohash_v1"]]
                or configured.get("infohash_v1", source["infohash_v1"]).lower() != source["infohash_v1"]
                or configured.get("layout", "files") != "files"):
            raise ValueError(f"{seed}: configured magnet refers to a different archive")
        source.update(configured)
    return with_peer_hints(source)


def game_files(files, tag, platform):
    stem = release.volume_stem(tag, platform) + "."
    parts = sorted(n for n in files if n.startswith(stem))
    if platform in ("linux-x86_64", "windows-x64", "macos-arm64"):
        direct = release.expected_original(tag, platform)
        if direct in files:
            if parts:
                raise ValueError("Mixed desktop release formats")
            return [direct]
    if platform == "android-arm64" and release.android_app(tag) in files:
        if parts:
            raise ValueError("Mixed Android release formats")
        return [release.android_app(tag)]
    if parts != [stem + f"{i:03d}" for i in range(1, len(parts) + 1)]:
        raise ValueError(f"{tag}: incomplete {platform} volumes")
    if platform == "ios-arm64":
        ipa = release.ipad_app(tag)
        if (ipa in files) != bool(parts):
            raise ValueError(f"{tag}: iPad needs IPA and resources")
        if parts:
            return [ipa, *parts]
    return parts


def entry(row):
    tag = row["tag_name"]
    return dict(tag=tag, published_at=row["published_at"],
                url=f"https://github.com/{REPO}/releases/tag/{tag}")


def delta_paths(row, game, number):
    asset = next(a for a in row["assets"] if a["name"] == "patch.json")
    if asset["size"] > 1 << 20:
        raise ValueError("oversized patch manifest")
    blob = api(f"releases/assets/{int(asset['id'])}", "-H", "Accept: application/octet-stream")
    if len(blob) != asset["size"] or asset["digest"] != "sha256:" + sha256(blob).hexdigest():
        raise ValueError("patch manifest changed during refresh")
    meta = json.loads(blob)
    if meta["schema"] != 2 or meta["game"] != game[1:] or meta["revision"] != number:
        raise ValueError("wrong patch manifest version")
    paths = [item["path"] for item in meta["images"]]
    check_paths(paths)
    for item in meta["images"]:
        if any(not re.fullmatch("[0-9a-f]{64}", item[k]) for k in ("sha256", "base_sha256")):
            raise ValueError("invalid patch image digest")
    return paths


def generate(rows):
    games, art, candidates = [], {}, {}
    for row in rows:
        if row["draft"] or row["prerelease"] or not row["published_at"]:
            continue
        tag = row["tag_name"]
        if match := GAME.fullmatch(tag):
            games.append((tuple(map(int, match.groups())), row))
        elif match := PATCH.fullmatch(tag):
            game, number = match.groups()
            if GAME.fullmatch(game):
                candidates.setdefault(game, []).append((int(number), row))
        elif match := ART.fullmatch(tag):
            work, scale, stamp = match.groups()
            datetime.strptime(stamp, "%Y%m%d")
            if work is None and (scale not in art or tag > art[scale]["tag_name"]):
                art[scale] = row

    # Older releases still supply the last public packages for iPad and macOS.
    platforms, releases = {}, {}
    for _, row in sorted(games, key=lambda r: r[0], reverse=True):
        tag = row["tag_name"]
        files = packages(row, "SHA256SUMS.txt")
        covered = set()
        for platform in release.DOWNLOAD_ORDER:
            names = game_files(files, tag, platform)
            covered.update(names)
            if names and platform not in platforms:
                platforms[platform] = tag
                releases.setdefault(tag, dict(**entry(row), notes=summaries(row.get("body") or "")))
        if covered != files.keys():
            raise ValueError(f"{tag}: unknown game package")
        if len(platforms) == len(release.DOWNLOAD_ORDER):
            break
    if not platforms:
        raise ValueError("No stable game releases")

    artwork = {}
    for scale, row in art.items():
        tag = row["tag_name"]
        stamp = tag.rsplit("-", 1)[1]
        files = packages(row, f"SHA256SUMS-{scale}.txt")
        count = len(files)
        expected = {f"clannad-remake-{tag}-{i:02d}-of-{count:02d}.zip" for i in range(1, count + 1)}
        if files.keys() != expected:
            raise ValueError(f"{tag}: incomplete artwork package")
        artwork[scale] = dict(**entry(row), version=stamp, parts=count, bytes=sum(files.values()))
    series = {}
    for game in sorted(candidates, key=lambda v: tuple(map(int, v[1:].split("."))), reverse=True)[:8]:
        covered = set()
        for number, row in sorted(candidates[game], key=lambda r: r[0], reverse=True):
            tag = row["tag_name"]
            name = f"clannad-remake-{tag}.zip"
            files = packages(row, "SHA256SUMS.txt")
            if files.keys() != {name, "patch.json"} or len(row["assets"]) != 3:
                raise ValueError(f"{tag}: invalid art patch files")
            asset = next(a for a in row["assets"] if a["name"] == name)
            patch = dict(**entry(row), bytes=files[name], sha256=asset["digest"][7:],
                         notes=summaries(row.get("body") or "")[:4])
            paths = delta_paths(row, game, number)
            if not covered.issuperset(paths):
                series.setdefault(game, []).append(dict(**patch, paths=paths))
                covered.update(paths)
    return dict(schema=1, repository=REPO, platforms=platforms, releases=releases,
                artwork=artwork, patch_series=series)


def encode(index):
    # Keep the index under 64 KiB. A missing path list can be read from
    # the ZIP directory with range requests, without fetching any images.
    def dump():
        return (json.dumps(index, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n").encode()
    data = dump()
    if len(data) > MAX_BYTES:
        items = [p for group in index["patch_series"].values() for p in group]
        for key in ("paths", "notes"):
            for item in sorted(items, key=lambda p: len(json.dumps(p[key])), reverse=True):
                if key == "paths":
                    del item[key]
                else:
                    item[key] = []
                data = dump()
                if len(data) <= MAX_BYTES:
                    return data
    return data


def optional_original_sums(row):
    assets = {a["name"]: a for a in row["assets"]}
    sums = assets.get("ORIGINAL-SHA256SUMS.txt")
    if not sums or sums["size"] > 128 * 1024:
        return {}, {}, {}
    data = api(f"releases/assets/{int(sums['id'])}", "-H", "Accept: application/octet-stream")
    if sums["digest"] != "sha256:" + sha256(data).hexdigest():
        raise ValueError(f"{row['tag_name']}: ORIGINAL-SHA256SUMS changed during refresh")
    text = data.decode("utf-8")
    return release.parse_checksums(text), release.original_sizes(text), release.original_payloads(text)


def packaging_for_platform(platform, file_names):
    if platform == "android-arm64":
        if len(file_names) == 1 and file_names[0].endswith(".apk"):
            return "android_apk", "raw"
        return "android_apk", "multi_volume_7z_then_raw"
    if platform == "ios-arm64":
        return "ios_unsigned_ipa", "ipa_and_multi_volume_7z_raw"
    if platform == "linux-x86_64":
        if len(file_names) == 1 and file_names[0].endswith(".tar.gz"):
            return "desktop_linux", "tar_gz"
        return "desktop_linux", "multi_volume_7z_then_tar_gz"
    if platform == "windows-x64":
        if len(file_names) == 1 and file_names[0].endswith(".zip"):
            return "desktop_windows", "zip"
        return "desktop_windows", "multi_volume_7z_then_zip"
    if platform == "macos-arm64":
        if len(file_names) == 1 and file_names[0].endswith(".zip"):
            return "desktop_macos", "zip"
        return "desktop_macos", "multi_volume_7z_then_zip"
    raise ValueError(f"unsupported platform: {platform}")


def generate_v2(rows, magnets=None):
    rows = list(rows)
    magnets = magnets or {}
    games, art_by_work, legacy_patches, content_rows, expansion_rows = [], {}, {}, {}, {}
    for row in rows:
        if row["draft"] or row["prerelease"] or not row["published_at"]:
            continue
        tag = row["tag_name"]
        if match := GAME.fullmatch(tag):
            games.append((tuple(map(int, match.groups())), row))
        elif match := PATCH.fullmatch(tag):
            game, number = match.groups()
            if GAME.fullmatch(game):
                legacy_patches.setdefault(game, []).append((int(number), row))
        elif match := CONTENT.fullmatch(tag):
            work, number = match.groups()
            content_rows.setdefault(work, []).append((int(number), row))
        elif match := EXPANSION.fullmatch(tag):
            work, number = match.groups()
            expansion_rows.setdefault(work, []).append((int(number), row))
        elif match := ART.fullmatch(tag):
            work, scale, stamp = match.groups()
            datetime.strptime(stamp, "%Y%m%d")
            work_key = work or "main"
            work_map = art_by_work.setdefault(work_key, {})
            if scale not in work_map or tag > work_map[scale]["tag_name"]:
                work_map[scale] = row

    platforms, releases = {}, {}
    for _, row in sorted(games, key=lambda r: r[0], reverse=True):
        tag = row["tag_name"]
        assets = {a["name"]: a for a in row["assets"]}
        files = packages(row, "SHA256SUMS.txt")
        orig_sums, orig_sizes, payloads = optional_original_sums(row)
        covered = set()
        for platform in release.DOWNLOAD_ORDER:
            names = game_files(files, tag, platform)
            covered.update(names)
            if names and platform not in platforms:
                platforms[platform] = tag
                install_kind, packaging = packaging_for_platform(platform, names)
                file_entries = [
                    dict(name=n, bytes=files[n], sha256=assets[n]["digest"][7:])
                    for n in names
                ]
                inner = None
                if "multi_volume_7z" in packaging:
                    expected_name = release.expected_original(tag, platform)
                    if expected_name not in orig_sums:
                        raise ValueError(f"{tag}: missing original digest for {expected_name}")
                    inner = dict(name=expected_name, bytes=orig_sizes.get(expected_name, 0),
                                 sha256=orig_sums[expected_name])
                p2p = magnets.get(f"{tag}:{platform}")
                if p2p and p2p.get("layout") == "inner":
                    if inner is None:
                        # A whole release already has the same layout as its torrent.
                        p2p = dict(p2p, layout="files") if len(names) == 1 else None
                    elif not inner["bytes"]:
                        # Legacy checksum files have no size for the unsplit torrent.
                        p2p = None
                total_bytes = sum(files[n] for n in names)
                rel_doc = releases.setdefault(
                    tag,
                    dict(
                        tag=tag,
                        published_at=row["published_at"],
                        notes=summaries(row.get("body") or ""),
                        artifacts={},
                    ),
                )
                rel_doc["artifacts"][platform] = dict(
                    install_kind=install_kind,
                    payload_sha256=payloads.get(release.expected_original(tag, platform)),
                    packaging=packaging,
                    disk_required_bytes=total_bytes * (4 if inner else 2),
                    inner=inner,
                    files=file_entries,
                    p2p=with_peer_hints(p2p),
                )
        if covered != files.keys():
            raise ValueError(f"{tag}: unknown game package")
        if len(platforms) == len(release.DOWNLOAD_ORDER):
            break
    if not platforms:
        raise ValueError("No stable game releases")

    artwork = {}
    for work_key, scales in art_by_work.items():
        for scale, row in scales.items():
            tag = row["tag_name"]
            stamp = tag.rsplit("-", 1)[1]
            assets = {a["name"]: a for a in row["assets"]}
            files = packages(row, f"SHA256SUMS-{scale}.txt")
            count = len(files)
            expected = [f"clannad-remake-{tag}-{i:02d}-of-{count:02d}.zip" for i in range(1, count + 1)]
            if set(files.keys()) != set(expected):
                raise ValueError(f"{tag}: incomplete artwork package")
            hashes = {}
            part_index = assets.get("hd-parts.json")
            if part_index:
                if part_index["size"] > 512 * 1024:
                    raise ValueError("HD part map too large")
                data = api(f"releases/assets/{int(part_index['id'])}", "-H", "Accept: application/octet-stream")
                if part_index["digest"] != "sha256:" + sha256(data).hexdigest():
                    raise ValueError("HD part map changed during refresh")
                hashes = json.loads(data)
                if set(hashes) != set(expected) or not all(
                    isinstance(items, list) and items and all(re.fullmatch(r"[0-9a-f]{64}", h) for h in items)
                    for items in hashes.values()
                ):
                    raise ValueError("Invalid HD part map")
            parts = [
                dict(
                    name=n,
                    bytes=files[n],
                    sha256=assets[n]["digest"][7:],
                    disk_required_bytes=files[n] * 2,
                    source_hashes=hashes.get(n, []),
                )
                for n in expected
            ]
            artwork.setdefault(work_key, {})[scale] = dict(
                work=work_key,
                scale=int(scale[0]),
                tag=tag,
                version=stamp,
                published_at=row["published_at"],
                notes=summaries(row.get("body") or "")[:4],
                parts=parts,
                p2p=with_peer_hints(magnets.get(tag)),
            )

    content_series = {}
    # Include new v2 content releases (`content-<work>-r<N>`)
    for work_key, items in content_rows.items():
        for number, row in sorted(items, key=lambda r: r[0], reverse=True):
            tag = row["tag_name"]
            assets = {a["name"]: a for a in row["assets"]}
            files = packages(row, "SHA256SUMS.txt")
            zip_name = f"clannad-remake-{tag}.zip"
            ui_name = f"clannad-remake-{tag}-ui.zip"
            ui_only = work_key == "tomoyo-after" and ui_name in files
            if ui_only:
                if zip_name in files:
                    raise ValueError(f"{tag}: ambiguous expansion delta")
                zip_name = ui_name
            if zip_name not in files:
                raise ValueError(f"{tag}: missing content archive {zip_name}")
            content_series.setdefault(work_key, []).append(
                dict(
                    tag=tag,
                    work=work_key,
                    revision=number,
                    min_engine_version="2.2.1",
                    max_engine_version=None,
                    required_capabilities=["expansion_delta_v2" if work_key == "tomoyo-after" else "art_group_v1"],
                    published_at=row["published_at"],
                    notes=summaries(row.get("body") or "")[:4],
                    packaging="zip",
                    effective_timing=("next_view_open" if ui_only else
                                      "next_launch" if work_key == "tomoyo-after" else "next_render_after_transition"),
                    disk_required_bytes=files[zip_name] * 2,
                    files=[dict(name=zip_name, bytes=files[zip_name], sha256=assets[zip_name]["digest"][7:])],
                    p2p=(expansion_source(row, files, zip_name, magnets.get(tag))
                         if work_key != "main" else with_peer_hints(magnets.get(tag))),
                    groups=[],
                    legacy_art_patch=False,
                )
            )
    # Also surface latest legacy art patches for the newest main game version so v2 clients catch up cleanly.
    newest_main_tag = platforms.get("linux-x86_64") or next(iter(platforms.values()))
    if newest_main_tag in legacy_patches:
        covered = set()
        for number, row in sorted(legacy_patches[newest_main_tag], key=lambda r: r[0], reverse=True):
            tag = row["tag_name"]
            name = f"clannad-remake-{tag}.zip"
            files = packages(row, "SHA256SUMS.txt")
            if files.keys() != {name, "patch.json"} or len(row["assets"]) != 3:
                raise ValueError(f"{tag}: invalid art patch files")
            asset = next(a for a in row["assets"] if a["name"] == name)
            paths = delta_paths(row, newest_main_tag, number)
            if not covered.issuperset(paths):
                covered.update(paths)
                content_series.setdefault("main", []).append(
                    dict(
                        tag=tag,
                        work="main",
                        revision=number,
                        min_engine_version=newest_main_tag[1:],
                        max_engine_version=newest_main_tag[1:],
                        required_capabilities=["art_group_v1"],
                        published_at=row["published_at"],
                        notes=summaries(row.get("body") or "")[:4],
                        packaging="zip",
                        effective_timing="next_render_after_transition",
                        disk_required_bytes=files[name] * 2,
                        files=[dict(name=name, bytes=files[name], sha256=asset["digest"][7:])],
                        p2p=with_peer_hints(magnets.get(tag)),
                        groups=[dict(id=f"legacy-art-{number}", effective_timing="next_render_after_transition", paths=paths)],
                        legacy_art_patch=True,
                    )
                )

    expansions = {
        "tomoyo-after": dict(
            work="tomoyo-after",
            story_id="tomoyo-after-june-28-after-08",
            title="智代 After",
            subtitle="It's a Wonderful Life",
            original_requirement="必须先结束本篇智代故事，之后才能进入《智代 After》。首次进入时需要自备含 SEEN.TXT 的《智代 After》RealLive 原版安装目录。",
            unlock_flag="@智代シナリオをクリアした",
            min_engine_version="2.2.1",
            latest_revision=0,
            published_at=None,
            notes=["支持独立下载安装、增量更新，卸载时保留全部存档与解锁进度。"],
            full_package=None,
            deltas=[],
        ),
        "hikari": dict(
            work="hikari",
            story_id="clannad-hikari-mimamoru-sakamichi-de",
            title="被光守望着的坡道",
            subtitle="光見守る坂道で",
            original_requirement="需自备《被光守望着的坡道》原版游戏资源目录。",
            unlock_flag=None,
            min_engine_version="2.3.0",
            latest_revision=0,
            published_at=None,
            notes=["独立资源包筹备中，发布后可直接在此查看、下载和更新。"],
            full_package=None,
            deltas=[],
        ),
    }
    for work_key, items in expansion_rows.items():
        latest_num, row = max(items, key=lambda r: r[0])
        tag = row["tag_name"]
        assets = {a["name"]: a for a in row["assets"]}
        files = packages(row, "SHA256SUMS.txt")
        zip_name = f"clannad-remake-{tag}.zip"
        if zip_name not in files:
            raise ValueError(f"{tag}: missing expansion archive {zip_name}")
        deltas = [d for d in content_series.get(work_key, []) if d["revision"] > latest_num]
        if work_key == "tomoyo-after" and any(
            d["revision"] != latest_num + i for i, d in enumerate(reversed(deltas), 1)
        ):
            raise ValueError("智代 After 缺少中间修订，请补齐差分或发布新的完整包")
        expansions[work_key].update(
            latest_revision=latest_num,
            published_at=row["published_at"],
            notes=summaries(row.get("body") or "")[:4] or expansions[work_key]["notes"],
            full_package=dict(
                tag=tag,
                packaging="zip",
                disk_required_bytes=files[zip_name] * 2,
                inner=None,
                files=[dict(name=zip_name, bytes=files[zip_name], sha256=assets[zip_name]["digest"][7:])],
                p2p=expansion_source(row, files, zip_name, magnets.get(tag)),
            ),
            deltas=deltas,
        )

    return dict(
        schema=2,
        repository=REPO,
        generated_at=datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        platforms=platforms,
        releases=releases,
        artwork=artwork,
        content_series=content_series,
        expansions=expansions,
    )


def sign_v2_envelope(index_v2, key_id, pem_key_path):
    payload = json.dumps(index_v2, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    with tempfile.TemporaryDirectory() as tmp:
        msg_path = Path(tmp) / "msg.bin"
        sig_path = Path(tmp) / "sig.bin"
        msg_path.write_bytes(MANIFEST_V2_DOMAIN + payload.encode("utf-8"))
        subprocess.run(
            ["openssl", "pkeyutl", "-sign", "-inkey", str(pem_key_path),
             "-rawin", "-in", str(msg_path), "-out", str(sig_path)],
            check=True,
        )
        sig = base64.b64encode(sig_path.read_bytes()).decode("ascii")
    envelope = dict(envelope_version=1, key_id=key_id, signature=sig, payload=payload)
    data = (json.dumps(envelope, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n").encode("utf-8")
    validate_v2_envelope(data)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--v2-output", type=Path, help="Optional path for signed v2/index.json envelope")
    parser.add_argument("--signing-key", type=Path, help="Ed25519 PEM private key for signing v2/index.json")
    parser.add_argument("--key-id", default="ed25519-2026-1")
    parser.add_argument("--magnets", type=Path, help="Optional JSON mapping release keys to P2P magnet descriptors")
    args = parser.parse_args()
    pages = json.loads(api("releases?per_page=100", "--paginate", "--slurp"))
    rows = [row for page in pages for row in page]
    index = generate(rows)
    data = encode(index)
    validate(data)
    args.output.write_bytes(data)
    if args.v2_output:
        if not args.signing_key:
            parser.error("--v2-output requires --signing-key")
        magnets = json.loads(args.magnets.read_text(encoding="utf-8")) if args.magnets else None
        index_v2 = generate_v2(rows, magnets=magnets)
        args.v2_output.parent.mkdir(parents=True, exist_ok=True)
        args.v2_output.write_bytes(sign_v2_envelope(index_v2, args.key_id, args.signing_key))
    print("Game:", index["platforms"], "Artwork:", list(index["artwork"]), "Patches:", sorted(index["patch_series"]))


if __name__ == "__main__":
    main()
