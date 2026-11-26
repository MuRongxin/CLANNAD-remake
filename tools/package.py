"""Bundle a native binary and its notices on the platform that built it."""
from pathlib import Path
import argparse,json,platform,shutil,subprocess,plistlib,tarfile,zipfile,sys

base=Path(__file__).resolve().parents[1]
parser=argparse.ArgumentParser()
parser.add_argument('--profile',choices=['release','debug'],default='release')
parser.add_argument('--target', choices=['x86_64-pc-windows-msvc', 'x86_64-pc-windows-gnu'],
                    help='build and package the specified Windows x64 target')
parser.add_argument('--windows-offline', action='store_true',
                    help='prepare a Windows x64 source kit with its compiler, dependencies and prepared media')
args=parser.parse_args()
system=platform.system().lower()
if args.windows_offline:
    if args.target and args.target != 'x86_64-pc-windows-gnu':
        parser.error('the offline toolchain targets x86_64-pc-windows-gnu')
    args.target = 'x86_64-pc-windows-gnu'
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
    library = None
    with subprocess.Popen(command, cwd=base, stdout=subprocess.PIPE, text=True,
                          encoding='utf-8') as build:
        for line in build.stdout:
            message = json.loads(line)
            if message['reason'] == 'build-script-executed' and 'out_dir' in message:
                build_dirs[message['package_id']] = Path(message['out_dir'])
            if args.windows_offline and message['reason'] == 'compiler-artifact' and message['target']['name'] == 'clannad_remake':
                library = next(path for path in message['filenames'] if path.endswith('.rlib'))
            if message['reason'] == 'compiler-artifact' and message['target']['name'] == 'clannad-remake':
                if message.get('executable'):
                    binary = Path(message['executable'])
                    package_id = message['package_id']
        if build.wait():
            raise SystemExit(build.returncode)
    if binary is None or package_id not in build_dirs:
        raise SystemExit('Cargo did not produce the Windows binary and standard.pak')
    if args.windows_offline:
        if library is None:
            raise SystemExit('Cargo did not produce the game library')
        subprocess.run([sys.executable, base/'packaging/windows-offline/package.py',
                        binary, library, build_dirs[package_id]], check=True)
        raise SystemExit(0)
    pack = build_dirs[package_id] / 'standard.pak'
    folder = 'clannad-remake-windows-x64'
    archive = base / 'dist' / (folder + '.zip')
    archive.parent.mkdir(exist_ok=True)
    from tempfile import NamedTemporaryFile
    with NamedTemporaryFile(dir=archive.parent, suffix='.tmp', delete=False) as temp:
        temporary = Path(temp.name)
    try:
        with zipfile.ZipFile(temporary, 'w', zipfile.ZIP_DEFLATED, compresslevel=1) as bundle:
            for source, name in [
                (binary, 'clannad-remake.exe'), (pack, 'standard.pak'),
                (base/'docs/windows.md', 'Windows使用说明.txt'),
                (base/'assets/fonts/OFL.txt', 'FONT-LICENSE.txt'),
                (base/'assets/branding/staff/OFL-Allura.txt', 'ALLURA-LICENSE.txt'),
                (base/'assets/audio/provenance.json', 'AUDIO-PROVENANCE.json'),
                (base/'assets/art/chapter-provenance.json', 'CHAPTER-ART-PROVENANCE.json'),
                (base/'assets/branding/provenance.json', 'BRAND-PROVENANCE.json'),
            ]:
                bundle.write(source, folder + '/' + name)
        temporary.replace(archive)
    finally:
        temporary.unlink(missing_ok=True)
    print('Archive:', archive)
    raise SystemExit(0)

arch=platform.machine().lower()
name=f'clannad-remake-{system}-{arch}'
output=base/'dist'/name
output.mkdir(parents=True,exist_ok=True)
source=base/'target'/args.profile/('clannad-remake.exe' if system=='windows' else 'clannad-remake')
if not source.exists():raise SystemExit(f'Build the executable first: {source}')
if system=='darwin':
    app=output/'CLANNAD.app/Contents'
    (app/'MacOS').mkdir(parents=True,exist_ok=True)
    binary=app/'MacOS/clannad-remake'
    with (app/'Info.plist').open('wb') as f:
        plistlib.dump(dict(CFBundleName='CLANNAD',CFBundleDisplayName='CLANNAD 春日坂道',CFBundleExecutable='clannad-remake',CFBundleIdentifier='org.springhill.clannad-remake',CFBundlePackageType='APPL',CFBundleShortVersionString='0.2.0',NSHighResolutionCapable=True),f)
else:binary=output/source.name
shutil.copy2(source,binary)
if system!='windows':binary.chmod(0o755)
if args.profile=='debug' and system=='linux' and shutil.which('strip'):
    subprocess.run(['strip',str(binary)],check=True)
for file,name_ in [(base/'README.md','README.md'),(base/'assets/fonts/OFL.txt','FONT-LICENSE.txt'),(base/'assets/audio/provenance.json','AUDIO-PROVENANCE.json'),(base/'art-prompts.json','ART-PROVENANCE.json'),(base/'assets/branding/provenance.json','BRAND-PROVENANCE.json'),(base/'assets/art/title-v1/provenance.json','TITLE-ART-PROVENANCE.json')]:
    if file.exists():shutil.copy2(file,output/name_)
chapter_art=base/'assets/art/chapter-provenance.json'
sans_provenance=base/'assets/fonts/sans-provenance.json'
if sans_provenance.exists():shutil.copy2(sans_provenance,output/'FONT-SANS-PROVENANCE.json')
font_provenance=base/'assets/fonts/semibold-provenance.json'
if font_provenance.exists():shutil.copy2(font_provenance,output/'FONT-SEMIBOLD-PROVENANCE.json')
if chapter_art.exists():shutil.copy2(chapter_art,output/'CHAPTER-ART-PROVENANCE.json')
chapter_verification=base/'assets/art/april22-verification.json'
if chapter_verification.exists():shutil.copy2(chapter_verification,output/'APRIL22-VERIFICATION.json')
new_verification=base/'assets/art/april23-25-verification.json'
if new_verification.exists():shutil.copy2(new_verification,output/'APRIL23-25-VERIFICATION.json')
misae_verification=base/'assets/art/misae-april22-25-verification.json'
if misae_verification.exists():shutil.copy2(misae_verification,output/'MISAE-APRIL22-25-VERIFICATION.json')
april26_verification=base/'assets/art/april26-verification.json'
if april26_verification.exists():shutil.copy2(april26_verification,output/'APRIL26-VERIFICATION.json')
lighting_art=base/'assets/art/scene-lighting/provenance.json'
if lighting_art.exists():shutil.copy2(lighting_art,output/'SCENE-LIGHTING-PROVENANCE.json')
calendar_art=base/'assets/art/calendar-v1/provenance.json'
if calendar_art.exists():shutil.copy2(calendar_art,output/'CALENDAR-ART-PROVENANCE.json')
music_loops=base/'assets/audio/music-loops.json'
if music_loops.exists():shutil.copy2(music_loops,output/'MUSIC-LOOPS.json')
legacy_guide=output/'docs/fuko-sprite-guide.md'
if legacy_guide.exists():legacy_guide.unlink()
for name_ in ['settings.md','original-reference.md','opening-eight-scenes.md','title-screen.md','chapters-v5.md','date-calendar.md',
              'music-playback.md','timeline.md','chapter-one-audit.md','chapter-one-observations.md','character-sprite-guide.md']:
    guide=base/'docs'/name_
    if guide.exists():
        (output/'docs').mkdir(exist_ok=True)
        shutil.copy2(guide,output/'docs'/name_)
if system=='linux':
    archive=output.with_suffix('.tar.gz')
    # Most of the embedded PNG/OGG data is already compressed.
    with tarfile.open(archive,'w:gz',compresslevel=1) as f:f.add(output,arcname=output.name)
else:
    archive=output.with_suffix('.zip')
    with zipfile.ZipFile(archive,'w',zipfile.ZIP_DEFLATED) as f:
        for p in output.rglob('*'):
            if p.is_file():f.write(p,p.relative_to(output.parent))
print('Native package:',output)
print('Archive:',archive)
