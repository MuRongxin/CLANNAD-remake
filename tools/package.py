"""Bundle a native binary and its notices on the platform that built it."""
from pathlib import Path
import argparse,hashlib,json,mmap,os,platform,shutil,subprocess,plistlib,tarfile,zipfile
from release_metadata import metadata, signing_identity, sign_archive, sign_windows_executable
from verify_audio_policy import check_binary, check_binary_marker, check_package


base=Path(__file__).resolve().parents[1]
FONT_NOTICES = [
    ('assets/fonts/OFL.txt', 'licenses/FONT-LICENSE.txt'),
    ('assets/branding/staff/OFL-Allura.txt', 'licenses/ALLURA-LICENSE.txt'),
    ('packaging/licenses/Noto-CJK-NOTICE.txt', 'licenses/NOTO-CJK-NOTICE.txt'),
]
REALLIVE_NOTICES = [
    ('packaging/licenses/RealLive-MPL-2.0.txt', 'licenses/reallive/MPL-2.0.txt'),
    ('src/tomoyo_after/scenario_lz.rs', 'licenses/reallive/scenario_lz.rs'),
]


def check_embedded_updater(binary, updater):
    payload = updater.read_bytes()
    if not payload.startswith(b'MZ'):
        raise SystemExit('The Windows updater is missing or is not an executable')
    with binary.open('rb') as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
        if data.find(payload) < 0:
            raise SystemExit('The Windows game executable does not contain the updater')


parser=argparse.ArgumentParser()
parser.add_argument('--profile',choices=['release','debug'],default='release')
parser.add_argument('--target', choices=['x86_64-pc-windows-msvc', 'x86_64-pc-windows-gnu'],
                    help='build and package the specified Windows x64 target')
parser.add_argument('--signing-config', type=Path, help='local publisher signing.json (never packaged)')
args=parser.parse_args()
from verify_audio_policy import check_source
check_source(base)
release=metadata()
identity=signing_identity(args.signing_config) if args.profile=='release' else None
system=platform.system().lower()
if system == 'windows' or args.target:
    # Cargo identifies the matching binaries and pack even with custom target dirs
    # or multiple profiles/toolchains in the same checkout.
    target = args.target or 'x86_64-pc-windows-msvc'
    folder = 'clannad-remake-windows-x64'
    archive = base / 'dist' / f'clannad-remake-v{release.version}-windows-x64.zip'
    archive.parent.mkdir(exist_ok=True)
    helper = base / 'target/windows-audio-helper'
    recipe = base / 'packaging/windows/build-audio-helper.sh'

    def build(package, environment=None):
        command = ['cargo', 'build', '--locked', '--package', package,
                   '--target', target, '--message-format=json-render-diagnostics']
        if args.profile == 'release':
            command.append('--release')
        binary = package_id = None
        build_dirs = {}
        with subprocess.Popen(command, cwd=base, stdout=subprocess.PIPE, text=True,
                              encoding='utf-8', env=environment) as process:
            for line in process.stdout:
                message = json.loads(line)
                if message['reason'] == 'build-script-executed' and 'out_dir' in message:
                    build_dirs[message['package_id']] = Path(message['out_dir'])
                if (message['reason'] == 'compiler-artifact'
                        and message['target']['name'] == package
                        and message.get('executable')):
                    binary = Path(message['executable'])
                    package_id = message['package_id']
            if process.wait():
                raise SystemExit(process.returncode)
        if binary is None:
            raise SystemExit(f'Cargo did not produce the Windows package {package}')
        return binary, package_id, build_dirs

    from tempfile import NamedTemporaryFile, TemporaryDirectory
    with TemporaryDirectory(dir=archive.parent, prefix='.clannad-windows-package-') as package_temp:
        package_temp = Path(package_temp)
        updater_binary, _, _ = build('clannad-updater')
        if identity is not None:
            signed_updater = package_temp / 'clannad-updater.exe'
            sign_windows_executable(updater_binary, signed_updater, identity)
            updater_binary = signed_updater
        environment = dict(os.environ, CLANNAD_UPDATER_BIN=str(updater_binary.resolve()))
        binary, package_id, build_dirs = build('clannad-remake', environment)
        if package_id not in build_dirs:
            raise SystemExit('Cargo did not produce the Windows binary and standard.pak')
        pack = build_dirs[package_id] / 'standard.pak'
        check_binary_marker(binary)
        if identity is not None:
            signed_binary = package_temp / 'clannad-remake.exe'
            sign_windows_executable(binary, signed_binary, identity)
            binary = signed_binary
        check_embedded_updater(binary, updater_binary)
        if system == 'linux':
            subprocess.run(['bash', str(recipe), str(helper)], check=True)
        if (not (helper/'recipe.sha256').is_file() or
                (helper/'recipe.sha256').read_text().strip() != hashlib.sha256(recipe.read_bytes()).hexdigest()):
            raise SystemExit('Prepare the audio helper in MSYS2 MINGW64: bash packaging/windows/build-audio-helper.sh')
        # Include the exact upstream source and build recipe used for this standalone program.
        source_archive = helper / (helper/'source.name').read_text().strip()
        helper_files = [
            (helper / 'ffmpeg.exe', 'tools/ffmpeg.exe'),
            (helper / 'COPYING.LGPLv2.1', 'licenses/ffmpeg/COPYING.LGPLv2.1'),
            (source_archive, 'licenses/ffmpeg/' + source_archive.name),
            (recipe, 'licenses/ffmpeg/build-audio-helper.sh'),
        ]
        with NamedTemporaryFile(dir=archive.parent, suffix='.tmp', delete=False) as temp:
            temporary = Path(temp.name)
        try:
            with zipfile.ZipFile(temporary, 'w', zipfile.ZIP_DEFLATED, compresslevel=6) as bundle:
                bundle.writestr(folder + '/assets/', b'', compress_type=zipfile.ZIP_STORED)
                for source, name in [
                    (binary, 'clannad-remake.exe'),
                    (pack, 'standard.pak'),
                    (base/'docs/windows.md', 'Windows使用说明.txt'),
                ] + helper_files + [(base/source, name) for source, name in FONT_NOTICES + REALLIVE_NOTICES]:
                    if name == 'standard.pak':
                        # Packed WebP/H.264/Ogg media barely shrinks further; fast deflate keeps build times short.
                        bundle.write(source, folder + '/' + name, compress_type=zipfile.ZIP_DEFLATED, compresslevel=1)
                    elif name.endswith('.tar.xz'):
                        bundle.write(source, folder + '/' + name, compress_type=zipfile.ZIP_STORED)
                    else:
                        bundle.write(source, folder + '/' + name, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
            temporary.replace(archive)
        finally:
            temporary.unlink(missing_ok=True)
    if identity is not None:
        sign_archive(archive, identity)
    print('Archive:', archive)
    raise SystemExit(0)

arch=platform.machine().lower()
name=f'clannad-remake-v{release.version}-{system}-{arch}'
output=base/'dist'/name
output.mkdir(parents=True,exist_ok=True)
package_files=[]
source=base/'target'/args.profile/('clannad-remake.exe' if system=='windows' else 'clannad-remake')
if not source.exists():raise SystemExit(f'Build the executable first: {source}')
check_binary(source)
if system=='darwin':
    app=output/'CLANNAD.app/Contents'
    (app/'MacOS').mkdir(parents=True,exist_ok=True)
    binary=app/'MacOS/clannad-remake'
    with (app/'Info.plist').open('wb') as f:
        plistlib.dump(dict(CFBundleName='CLANNAD',CFBundleDisplayName='CLANNAD 春日坂道',CFBundleExecutable='clannad-remake',CFBundleIdentifier='org.springhill.clannad-remake',CFBundlePackageType='APPL',CFBundleShortVersionString=release.version,CFBundleVersion=str(release.build),NSHumanReadableCopyright=release.publisher,NSHighResolutionCapable=True),f)
    package_files.append(app/'Info.plist')
else:binary=output/source.name
shutil.copy2(source,binary)
package_files.append(binary)
if system!='windows':binary.chmod(0o755)
updater_name = 'clannad-updater.exe' if system=='windows' else 'clannad-updater'
updater_source = base/'target'/args.profile/updater_name
if system == 'linux' and not updater_source.is_file():
    raise SystemExit("Build clannad-updater alongside clannad-remake before packaging")
if updater_source.is_file():
    updater_dest = (output/'CLANNAD.app/Contents/MacOS'/updater_name) if system=='darwin' else (output/updater_name)
    shutil.copy2(updater_source, updater_dest)
    if system!='windows': updater_dest.chmod(0o755)
    package_files.append(updater_dest)
if system=='linux':
    recipe = base / 'packaging/linux/build-audio-helper.sh'
    helper = base / 'target/linux-audio-helper'
    subprocess.run(['bash', str(recipe), str(helper)], check=True)
    archive_name = (helper / 'source.name').read_text().strip()
    linux_files = [
        (helper / 'ffmpeg', 'tools/ffmpeg'),
        (helper / 'COPYING.LGPLv2.1', 'licenses/ffmpeg/COPYING.LGPLv2.1'),
        (helper / archive_name, 'licenses/ffmpeg/' + archive_name),
        (recipe, 'licenses/ffmpeg/build-audio-helper.sh'),
        (base / 'packaging/linux/README.txt', 'README-Linux.txt'),
    ]
    for relative in ('tools/install_linux_desktop.py',
                     'packaging/linux/org.springhill.clannad-remake.desktop.in',
                     'assets/branding/app-icon.png'):
        linux_files.append((base / relative, relative))
    for origin, relative in linux_files:
        destination = output / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(origin, destination)
        package_files.append(destination)
if args.profile=='debug' and system=='linux' and shutil.which('strip'):
    subprocess.run(['strip',str(binary)],check=True)
# Ship player-facing runtime files and notices; development records stay in Git.
for relative, name_ in FONT_NOTICES:
    destination=output/name_
    destination.parent.mkdir(parents=True,exist_ok=True)
    shutil.copy2(base/relative,destination)
    package_files.append(destination)
for origin, relative in REALLIVE_NOTICES:
    destination = output / relative
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(base / origin, destination)
    package_files.append(destination)
if system=='linux':
    check_package(output)
    archive=output.with_name(output.name+'.tar.gz')
    # Most of the embedded PNG/OGG data is already compressed.
    with tarfile.open(archive,'w:gz',compresslevel=1) as f:
        for p in package_files:
            f.add(p,arcname=p.relative_to(output.parent),recursive=False)
else:
    check_package(output)
    archive=output.with_name(output.name+'.zip')
    with zipfile.ZipFile(archive,'w',zipfile.ZIP_DEFLATED) as f:
        for p in package_files:
            f.write(p,p.relative_to(output.parent))
print('Native package:',output)
print('Archive:',archive)

if identity is not None:
    sign_archive(archive, identity)
