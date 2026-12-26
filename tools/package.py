"""Bundle a native binary and its notices on the platform that built it."""
from pathlib import Path
import argparse,hashlib,json,os,platform,shutil,subprocess,plistlib,tarfile,zipfile
from release_metadata import metadata, signing_identity, sign_archive, sign_windows_executable
from verify_audio_policy import check_binary, check_binary_marker, check_package


base=Path(__file__).resolve().parents[1]

def build_steam(out):
    # The original game only ships a 32-bit Steam API. Reuse the Windows
    # toolchain and the same ID mapping as the legacy importer.
    rows = json.loads((base/'assets/legacy/achievements.json').read_text(encoding='utf-8'))['rows']
    rows.sort(key=lambda row: row['id'])
    if [row['id'] for row in rows] != list(range(1, 23)):
        raise ValueError('Unexpected Steam achievement IDs')
    (out/'achievements.inc').write_text(',\n'.join(json.dumps(row['steam_name']) for row in rows))
    source = base/'packaging/windows/steam.cpp'
    binary = out/'RemakeSteam.exe'
    if os.name == 'nt':
        vswhere = Path(os.environ['ProgramFiles(x86)'])/'Microsoft Visual Studio/Installer/vswhere.exe'
        vs = subprocess.check_output([vswhere, '-latest', '-products', '*', '-requires',
            'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath',
            '-utf8'], encoding='utf-8').strip()
        setup = Path(vs)/'VC/Auxiliary/Build/vcvars32.bat'
        subprocess.run('call "%VCVARS%" >nul && cl /nologo /O2 /MT /EHsc /I. "%STEAM_SRC%" '
                       'crypt32.lib /Fe:RemakeSteam.exe', shell=True, cwd=out, check=True,
                       env={**os.environ, 'VCVARS': str(setup), 'STEAM_SRC': str(source)})
    else:
        subprocess.run(['i686-w64-mingw32-g++', '-O2', '-static', '-s', '-municode',
                        '-I.', source, '-lcrypt32', '-o', binary], cwd=out, check=True)
    return binary

FONT_NOTICES = [
    ('assets/fonts/OFL.txt', 'licenses/FONT-LICENSE.txt'),
    ('assets/branding/staff/OFL-Allura.txt', 'licenses/ALLURA-LICENSE.txt'),
    ('packaging/licenses/Noto-CJK-NOTICE.txt', 'licenses/NOTO-CJK-NOTICE.txt'),
]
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
    # Cargo identifies the matching binary and pack even with custom target dirs
    # or multiple profiles/toolchains in the same checkout.
    target = args.target or 'x86_64-pc-windows-msvc'
    command = ['cargo', 'build', '--locked', '--bin', 'clannad-remake', '--target', target,
               '--message-format=json-render-diagnostics']
    if args.profile == 'release':
        command.append('--release')
    binary = package_id = None
    build_dirs = {}
    with subprocess.Popen(command, cwd=base, stdout=subprocess.PIPE, text=True,
                          encoding='utf-8') as build:
        for line in build.stdout:
            message = json.loads(line)
            if message['reason'] == 'build-script-executed' and 'out_dir' in message:
                build_dirs[message['package_id']] = Path(message['out_dir'])
            if message['reason'] == 'compiler-artifact' and message['target']['name'] == 'clannad-remake':
                if message.get('executable'):
                    binary = Path(message['executable'])
                    package_id = message['package_id']
        if build.wait():
            raise SystemExit(build.returncode)
    if binary is None or package_id not in build_dirs:
        raise SystemExit('Cargo did not produce the Windows binary and standard.pak')
    pack = build_dirs[package_id] / 'standard.pak'
    check_binary_marker(binary)
    steam = build_steam(build_dirs[package_id])
    helper = base / 'target/windows-audio-helper'
    recipe = base / 'packaging/windows/build-audio-helper.sh'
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
    folder = 'clannad-remake-windows-x64'
    archive = base / 'dist' / f'clannad-remake-v{release.version}-windows-x64.zip'
    archive.parent.mkdir(exist_ok=True)
    from tempfile import NamedTemporaryFile
    with NamedTemporaryFile(dir=archive.parent, suffix='.tmp', delete=False) as temp:
        temporary = Path(temp.name)
    signed_binary = temporary.with_suffix('.exe')
    signed_steam = temporary.with_suffix('.steam.exe')
    try:
        if identity is not None:
            sign_windows_executable(binary, signed_binary, identity)
            sign_windows_executable(steam, signed_steam, identity)
            binary = signed_binary
            steam = signed_steam
        with zipfile.ZipFile(temporary, 'w', zipfile.ZIP_DEFLATED, compresslevel=1) as bundle:
            bundle.writestr(folder + '/assets/', b'', compress_type=zipfile.ZIP_STORED)
            for source, name in [
                (binary, 'clannad-remake.exe'), (pack, 'standard.pak'),
                (steam, 'tools/RemakeSteam.exe'),
                (base/'docs/windows.md', 'Windows使用说明.txt'),
            ] + helper_files + [(base/source, name) for source, name in FONT_NOTICES]:
                bundle.write(source, folder + '/' + name)
        temporary.replace(archive)
    finally:
        temporary.unlink(missing_ok=True)
        signed_binary.unlink(missing_ok=True)
        signed_steam.unlink(missing_ok=True)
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
if system=='linux':
    for relative in ['tools/install_linux_desktop.py',
                     'packaging/linux/org.springhill.clannad-remake.desktop.in',
                     'assets/branding/app-icon.png']:
        destination=output/relative
        destination.parent.mkdir(parents=True,exist_ok=True)
        shutil.copy2(base/relative,destination)
        package_files.append(destination)
    shutil.copy2(base/'packaging/linux/README.txt',output/'README-Linux.txt')
    package_files.append(output/'README-Linux.txt')
if args.profile=='debug' and system=='linux' and shutil.which('strip'):
    subprocess.run(['strip',str(binary)],check=True)
# Ship player-facing runtime files and notices; development records stay in Git.
for relative, name_ in FONT_NOTICES:
    destination=output/name_
    destination.parent.mkdir(parents=True,exist_ok=True)
    shutil.copy2(base/relative,destination)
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
