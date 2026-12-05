// One wizard for the two halves a sideloaded build cannot ship with: the media
// pack and the player's own installation. Both belong in the same Documents
// folder, so a single screen covers them -- shown before the runtime starts
// when the pack is missing, and again after it when only the audio folder is.
#import "setup.h"

#import <CommonCrypto/CommonDigest.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <errno.h>
#include <sys/stat.h>

extern const char *clannad_ios_pack_sha256(void);
extern const char *clannad_ios_pack_check(void);
extern void clannad_ios_check_directory(const char *);

static NSString *const BookmarkKey = @"CLANNADOriginalDirectory";
static NSString *const StampKey = @"verifiedPack";
static NSString *const ReadmeName = @"如何安装.txt";

#pragma mark - Documents

static void WriteReadme(NSString *documents) {
    NSFileManager *manager = NSFileManager.defaultManager;
    [manager removeItemAtPath:[documents stringByAppendingPathComponent:@"如何安装资源包.txt"] error:nil];
    NSString *path = [documents stringByAppendingPathComponent:ReadmeName];
    NSString *text =
        @"运行本游戏需要往本目录里放下面两个文件：\n"
        @"\n"
        @"1. standard.pak —— 与本次安装包同一次构建下载的资源包，如果资源包没有变化可以沿用。\n"
        @"2. 《CLANNAD》原版游戏文件夹 —— 本游戏需要借用其中的资源。\n"
        @"\n"
        @"打开游戏后在向导中检查这两项；然后即可开始游戏。\n"
        @"存档保存在 saves 文件夹，你可以自行备份或替换。\n";
    if (![text isEqualToString:[NSString stringWithContentsOfFile:path encoding:NSUTF8StringEncoding error:nil]])
        [text writeToFile:path atomically:YES encoding:NSUTF8StringEncoding error:nil];
}

NSString *ClannadDocuments(void) {
    static NSString *cached;
    if (cached != nil) return cached;
    NSString *path =
        NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
    NSFileManager *manager = NSFileManager.defaultManager;
    // The folder only shows up in the Files app once it exists, and a re-signed
    // build does not always keep UIFileSharingEnabled, so the app creates the
    // folder and the instructions itself.
    if ([manager createDirectoryAtPath:path withIntermediateDirectories:YES attributes:nil error:nil] ||
        [manager fileExistsAtPath:path])
        WriteReadme(path);
    cached = path;
    return path;
}

NSString *ClannadPackPath(void) {
    return [ClannadDocuments() stringByAppendingPathComponent:@"standard.pak"];
}

/// Device, inode, size and both timestamps: a pack found by the Files app is
/// not signed, so identity plus a recorded digest is all the proof there is
/// that this build already hashed it.
static NSString *PackStamp(void) {
    struct stat info;
    if (stat(ClannadPackPath().fileSystemRepresentation, &info) != 0 || !S_ISREG(info.st_mode))
        return nil;
    return [NSString stringWithFormat:@"%s/%llu/%llu/%lld/%lld/%ld/%lld/%ld",
        clannad_ios_pack_sha256(), (unsigned long long)info.st_dev, (unsigned long long)info.st_ino,
        (long long)info.st_size, (long long)info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec,
        (long long)info.st_ctimespec.tv_sec, info.st_ctimespec.tv_nsec];
}

bool ClannadPackVerified(void) {
    return [PackStamp() isEqualToString:[NSUserDefaults.standardUserDefaults stringForKey:StampKey]];
}

static void ForgetPack(void) {
    [NSUserDefaults.standardUserDefaults removeObjectForKey:StampKey];
}

static void PreparePack(void) {
    NSString *path = ClannadPackPath();
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return;
    NSURL *url = [NSURL fileURLWithPath:path];
    // 4.5 GB must stay out of iCloud backups, and the pack is read immediately
    // at launch, before the device is necessarily unlocked.
    [url setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:nil];
    [NSFileManager.defaultManager setAttributes:@{NSFileProtectionKey: NSFileProtectionNone}
                                   ofItemAtPath:path
                                          error:nil];
}

#pragma mark - Original installation

// The runtime never looks at folder names or SEEN.TXT. It walks the chosen tree
// (16 levels, 100k entries) and sorts every file by extension and stem:
// `BGM*.nwa` is music, any other `.nwa` an effect, `Z0000.ovk` a voice archive,
// `.wmv`/`.omv` a movie. Two different files claiming one id is a hard error,
// which is why picking an ancestor of two copies backfires. So the native side
// mirrors that rule instead of inventing its own: a folder that holds the audio
// is an installation even when SEEN.TXT is not at that level.
static BOOL HasGameFile(NSURL *path) {
    NSString *extension = path.pathExtension.lowercaseString;
    NSString *stem = path.lastPathComponent.stringByDeletingPathExtension.uppercaseString;
    if ([extension isEqualToString:@"nwa"]) return YES;
    if ([extension isEqualToString:@"wmv"] || [extension isEqualToString:@"omv"]) return YES;
    if ([extension isEqualToString:@"ovk"] && stem.length == 5 && [stem hasPrefix:@"Z"]) {
        NSString *tail = [stem substringWithRange:NSMakeRange(1, 4)];
        NSCharacterSet *digits = NSCharacterSet.decimalDigitCharacterSet;
        return [tail rangeOfCharacterFromSet:digits.invertedSet].location == NSNotFound;
    }
    return NO;
}

/// How many of the runtime's audio category folders sit directly in `folder`.
/// The game root is the layer that *holds* `bgm/ koe/ wav/ mov/`, not any of
/// them: the runtime walks everything below its root, so handing it `wav/`
/// reduces the whole check to effects and reports every other group as missing.
static NSInteger CategoryCount(NSURL *folder) {
    NSFileManager *manager = NSFileManager.defaultManager;
    NSSet *names = [NSSet setWithArray:@[@"bgm", @"koe", @"wav", @"mov"]];
    NSInteger found = 0;
    for (NSString *name in [manager contentsOfDirectoryAtPath:folder.path error:nil] ?: @[]) {
        if (![names containsObject:name.lowercaseString]) continue;
        BOOL directory = NO;
        if ([manager fileExistsAtPath:[folder.path stringByAppendingPathComponent:name]
                          isDirectory:&directory] && directory)
            found++;
    }
    return found;
}

/// A bounded walk, shaped like the runtime's but short enough to run while the
/// player waits.
static BOOL Sniff(NSURL *folder, NSInteger depth, NSInteger *budget) {
    NSFileManager *manager = NSFileManager.defaultManager;
    for (NSString *name in [manager contentsOfDirectoryAtPath:folder.path error:nil] ?: @[]) {
        if (--*budget < 0) return NO;
        NSURL *path = [folder URLByAppendingPathComponent:name];
        NSNumber *directory = nil;
        [path getResourceValue:&directory forKey:NSURLIsDirectoryKey error:nil];
        if (!directory.boolValue) {
            if (HasGameFile(path)) return YES;
            continue;
        }
        if ([name isEqualToString:@"saves"] || [name isEqualToString:@".git"]) continue;
        if (depth < 3 && Sniff(path, depth + 1, budget)) return YES;
    }
    return NO;
}

/// A category folder handed over as the root would hide every other group
/// from the runtime, so climb out of one before checking.
static NSURL *RootOf(NSURL *folder) {
    NSSet *names = [NSSet setWithArray:@[@"bgm", @"koe", @"wav", @"mov"]];
    if ([names containsObject:folder.lastPathComponent.lowercaseString])
        return [folder URLByDeletingLastPathComponent];
    return folder;
}

/// The layer to hand the runtime: the one holding the category folders. One
/// level down covers the usual "game copied inside another folder" layout.
static NSURL *ResolveInstall(NSURL *folder) {
    NSFileManager *manager = NSFileManager.defaultManager;
    if (folder == nil || ![manager fileExistsAtPath:folder.path isDirectory:NULL]) return nil;
    if (CategoryCount(folder) >= 2) return folder;
    for (NSString *name in [manager contentsOfDirectoryAtPath:folder.path error:nil] ?: @[]) {
        NSURL *inner = [folder URLByAppendingPathComponent:name];
        if (![manager fileExistsAtPath:inner.path isDirectory:NULL]) continue;
        if (CategoryCount(inner) >= 2) return inner;
    }
    // Deeper than that: hand over this layer and let the runtime walk it, which
    // is still correct as long as it is the outer layer, never an inner one.
    NSInteger budget = 20000;
    return Sniff(folder, 0, &budget) ? folder : nil;
}

/// The copy the player dropped in through the Files app. Needs no picker and no
/// security scope, which also makes it the way out when the system refuses to
/// hand a folder over at all.
static NSURL *CopiedInstall(void) {
    NSFileManager *manager = NSFileManager.defaultManager;
    NSString *documents = ClannadDocuments();
    // The player may have put `bgm/ koe/ ...` straight into the app folder.
    NSURL *root = ResolveInstall([NSURL fileURLWithPath:documents]);
    if (root) return root;
    for (NSString *name in [manager contentsOfDirectoryAtPath:documents error:nil] ?: @[]) {
        if ([name isEqualToString:@"saves"] || [name.pathExtension.lowercaseString isEqualToString:@"pak"])
            continue;
        NSURL *found = ResolveInstall([NSURL fileURLWithPath:[documents stringByAppendingPathComponent:name]]);
        if (found) return found;
    }
    return nil;
}

static NSURL *SavedInstall(void) {
    NSData *data = [NSUserDefaults.standardUserDefaults dataForKey:BookmarkKey];
    if (data == nil) return nil;
    BOOL stale = NO;
    return [NSURL URLByResolvingBookmarkData:data
                                     options:0
                               relativeToURL:nil
                         bookmarkDataIsStale:&stale
                                       error:nil];
}

static void SaveInstall(NSURL *url) {
    NSData *bookmark = [url bookmarkDataWithOptions:NSURLBookmarkCreationMinimalBookmark
                     includingResourceValuesForKeys:nil
                                      relativeToURL:nil
                                              error:nil];
    if (bookmark) [NSUserDefaults.standardUserDefaults setObject:bookmark forKey:BookmarkKey];
}

#pragma mark - Trace

// A sideloaded build has no reachable device log, and a check that dies quietly
// is indistinguishable from a dead button, so the evidence is kept on screen
// and in Documents.
static NSMutableString *Trace;
static UITextView *TraceView;
static NSString *TraceFile;

static void TraceInit(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        Trace = [NSMutableString new];
        TraceFile = [ClannadDocuments() stringByAppendingPathComponent:@"setup.log"];
        [@"" writeToFile:TraceFile atomically:YES encoding:NSUTF8StringEncoding error:nil];
    });
}

static void TraceAppend(NSString *line) {
    TraceInit();
    NSLog(@"[clannad-setup] %@", line);
    dispatch_async(dispatch_get_main_queue(), ^{
        [Trace appendFormat:@"%@\n", line];
        if (TraceView != nil) {
            TraceView.text = Trace;
            [TraceView scrollRangeToVisible:NSMakeRange(TraceView.text.length, 0)];
        }
        NSFileHandle *handle = [NSFileHandle fileHandleForWritingAtPath:TraceFile];
        [handle seekToEndOfFile];
        [handle writeData:[[line stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding]];
        [handle closeFile];
    });
}

#pragma mark - Wizard

static ClannadSetupController *active;

static UIViewController *Host(void) {
    UIViewController *host = nil;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows)
            if (window.isKeyWindow) host = window.rootViewController;
    }
    while (host.presentedViewController) host = host.presentedViewController;
    return host;
}

@interface ClannadSetupController () <UIDocumentPickerDelegate>
@property(nonatomic) BOOL runtime;
@property(nonatomic, strong) UILabel *pakState;
@property(nonatomic, strong) UILabel *folderState;
@property(nonatomic, strong) UILabel *footer;
@property(nonatomic, strong) UIButton *pakButton;
@property(nonatomic, strong) UIButton *folderButton;
@property(nonatomic, strong) UIButton *scanButton;
@property(nonatomic, strong) UIStackView *logBox;
@property(nonatomic, strong) NSURL *url;
@property(nonatomic) BOOL scoped;
@property(nonatomic) BOOL pakReady;
@property(nonatomic) BOOL folderReady;
@property(nonatomic) BOOL pakBusy;
@property(nonatomic) BOOL folderBusy;
@property(nonatomic) BOOL pickingPack;
@property(nonatomic, copy) NSArray<NSURL *> *queue;
@property(nonatomic) NSUInteger attempt;
@property(nonatomic, copy) NSString *reason;
@property(nonatomic) BOOL started;
@end

@implementation ClannadSetupController

+ (instancetype)setupControllerInRuntime:(BOOL)runtime {
    ClannadSetupController *wizard = [ClannadSetupController new];
    wizard.runtime = runtime;
    return wizard;
}

#pragma mark Layout

static UILabel *Line(NSString *text, UIFontTextStyle style, UIColor *color) {
    UILabel *label = [UILabel new];
    label.text = text;
    label.font = [UIFont preferredFontForTextStyle:style];
    label.textColor = color;
    label.numberOfLines = 0;
    return label;
}

static UIButton *Action(NSString *title, id target, SEL action) {
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    [button setTitle:title forState:UIControlStateNormal];
    button.titleLabel.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
    button.contentHorizontalAlignment = UIControlContentHorizontalAlignmentLeft;
    button.titleLabel.numberOfLines = 0;
    [button addTarget:target action:action forControlEvents:UIControlEventTouchUpInside];
    [button.heightAnchor constraintGreaterThanOrEqualToConstant:44].active = YES;
    return button;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;

    UILabel *title = Line(@"准备游戏数据", UIFontTextStyleTitle2, UIColor.labelColor);
    title.font = [UIFont preferredFontForTextStyle:UIFontTextStyleTitle2];
    UILabel *lead = Line(@"您现在看到的是重制版的程序框体，游戏还需要两部分才能运行：\n",
                         UIFontTextStyleSubheadline, UIColor.secondaryLabelColor);

    // Part one: the media pack.
    UILabel *pakTitle = Line(@"① 资源包 standard.pak", UIFontTextStyleHeadline, UIColor.labelColor);
    self.pakState = Line(@"", UIFontTextStyleCallout, UIColor.secondaryLabelColor);
    self.pakButton = Action(@"选择 standard.pak", self, @selector(choosePack));
    UILabel *pakHint = Line(@"从与本次安装包同一次构建下载的 standard.pak。"
                             "也可以先用「文件」App 直接放进本应用的文件夹（建议）",
                            UIFontTextStyleCaption1, UIColor.tertiaryLabelColor);

    // Part two: the original installation, the only source of audio.
    UILabel *folderTitle = Line(@"② 《CLANNAD》原版游戏文件夹", UIFontTextStyleHeadline, UIColor.labelColor);
    self.folderState = Line(@"", UIFontTextStyleCallout, UIColor.secondaryLabelColor);
    self.folderButton = Action(@"选择文件夹", self, @selector(chooseFolder));
    self.scanButton = Action(@"重新扫描「文件」App 中的 CLANNAD", self, @selector(scanFolder));
    UILabel *folderHint = Line(@"您需要将整个原版游戏目录原样复制。推荐直接拖进「文件」App 的"
                                "「我的 iPhone 或 iPad / CLANNAD」，应用会自动识别。",
                               UIFontTextStyleCaption1, UIColor.tertiaryLabelColor);

    self.footer = Line(@"", UIFontTextStyleFootnote, UIColor.secondaryLabelColor);

    UITextView *log = [UITextView new];
    log.editable = NO;
    log.scrollEnabled = YES;
    log.font = [UIFont monospacedSystemFontOfSize:10 weight:UIFontWeightRegular];
    log.textColor = UIColor.secondaryLabelColor;
    log.backgroundColor = UIColor.secondarySystemBackgroundColor;
    log.layer.cornerRadius = 8;
    log.text = Trace ?: @"";
    [log.heightAnchor constraintEqualToConstant:132].active = YES;
    TraceView = log;
    self.logBox = [UIStackView new];
    self.logBox.axis = UILayoutConstraintAxisVertical;
    self.logBox.spacing = 6;
    [self.logBox addArrangedSubview:Line(@"诊断信息", UIFontTextStyleCaption1, UIColor.secondaryLabelColor)];
    [self.logBox addArrangedSubview:log];
    self.logBox.hidden = YES;

    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:@[
        title, lead, pakTitle, self.pakState, self.pakButton, pakHint,
        folderTitle, self.folderState, self.folderButton, self.scanButton, folderHint,
        self.footer, self.logBox
    ]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 10;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [stack setCustomSpacing:20 afterView:lead];
    [stack setCustomSpacing:20 afterView:pakHint];

    UIScrollView *scroll = [UIScrollView new];
    scroll.alwaysBounceVertical = YES;
    scroll.translatesAutoresizingMaskIntoConstraints = NO;
    [scroll addSubview:stack];
    [self.view addSubview:scroll];
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [scroll.topAnchor constraintEqualToAnchor:safe.topAnchor],
        [scroll.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor],
        [scroll.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [scroll.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
        [stack.topAnchor constraintEqualToAnchor:scroll.contentLayoutGuide.topAnchor constant:24],
        [stack.bottomAnchor constraintEqualToAnchor:scroll.contentLayoutGuide.bottomAnchor constant:-24],
        [stack.leadingAnchor constraintEqualToAnchor:scroll.frameLayoutGuide.leadingAnchor constant:24],
        [stack.trailingAnchor constraintEqualToAnchor:scroll.frameLayoutGuide.trailingAnchor constant:-24],
    ]];
}

- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    if (self.started) return;
    self.started = YES;
    [self begin];
}

- (void)refresh {
    BOOL ready = self.pakReady && self.folderReady;
    self.pakButton.hidden = self.runtime || self.pakReady;
    self.pakButton.enabled = !self.pakBusy;
    self.folderButton.enabled = !self.folderBusy;
    self.scanButton.enabled = !self.folderBusy;
    if (self.runtime) {
        self.footer.text = self.folderReady ? @"原版资源通过核验，正在进入游戏…"
                                            : @"核验通过后会自动进入游戏。";
    } else if (ready) {
        self.footer.text = @"两部分都已就绪。请从后台关闭 CLANNAD，再重新打开。";
    } else {
        self.footer.text = @"两部分都就绪后才能开始游戏。";
    }
}

- (void)reveal {
    self.logBox.hidden = NO;
}

#pragma mark Pack

- (void)begin {
    TraceAppend([NSString stringWithFormat:@"begin: runtime=%d", (int)self.runtime]);
    if (self.runtime) {
        self.pakReady = YES;
        self.pakState.text = @"✓ 已就绪（已挂载）";
        [self refresh];
        [self findOriginal];
        return;
    }
    [self refresh];
    [self verifyPack];
    [self locateOriginal];
}

- (void)verifyPack {
    NSString *path = ClannadPackPath();
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) {
        self.pakReady = NO;
        self.pakState.text = @"✗ 还没有 standard.pak";
        [self refresh];
        return;
    }
    if (ClannadPackVerified()) {
        [self confirmPack];
        return;
    }
    [self hashPack:[NSURL fileURLWithPath:path]];
}

/// Hash a pack that is already in place, without copying it anywhere.
- (void)hashPack:(NSURL *)url {
    if (self.pakBusy) return;
    self.pakBusy = YES;
    self.pakState.text = @"正在核验 standard.pak…";
    [self refresh];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSString *before = PackStamp();
        NSError *error = nil;
        NSFileHandle *input = [NSFileHandle fileHandleForReadingFromURL:url error:&error];
        CC_SHA256_CTX hash;
        CC_SHA256_Init(&hash);
        unsigned long long read = 0;
        while (!error) {
            @autoreleasepool {
                NSData *chunk = [input readDataUpToLength:4u << 20 error:&error];
                if (!chunk.length) break;
                CC_SHA256_Update(&hash, chunk.bytes, (CC_LONG)chunk.length);
                read += chunk.length;
                if ((read >> 20) % 256 == 0) {
                    unsigned long long mb = read >> 20;
                    dispatch_async(dispatch_get_main_queue(), ^{
                      if (self.pakBusy)
                          self.pakState.text = [NSString stringWithFormat:@"正在核验 standard.pak… %llu MB", mb];
                    });
                }
            }
        }
        [input closeAndReturnError:nil];
        NSString *digest = [self finishHash:&hash];
        BOOL same = !error && [digest isEqualToString:[NSString stringWithUTF8String:clannad_ios_pack_sha256()]] &&
                    [before isEqualToString:PackStamp()];
        NSString *reason = error ? error.localizedDescription
                                 : @"standard.pak 与本次安装包不匹配（可能是旧版本），请重新选择。";
        dispatch_async(dispatch_get_main_queue(), ^{
          self.pakBusy = NO;
          if (!same) {
              TraceAppend([NSString stringWithFormat:@"pack: %@", reason]);
              self.pakReady = NO;
              self.pakState.text = [@"✗ " stringByAppendingString:reason];
              ForgetPack();
              [self reveal];
              [self refresh];
              return;
          }
          PreparePack();
          [NSUserDefaults.standardUserDefaults setObject:PackStamp() forKey:StampKey];
          [self confirmPack];
        });
    });
}

- (NSString *)finishHash:(CC_SHA256_CTX *)hash {
    unsigned char bytes[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256_Final(bytes, hash);
    NSMutableString *hex = [NSMutableString string];
    for (NSUInteger i = 0; i < sizeof(bytes); i++) [hex appendFormat:@"%02x", bytes[i]];
    return hex;
}

/// Ask the runtime whether it would actually mount this file. Checks the header
/// and the slot count without keeping the mapping, so a replacement pack is
/// never judged by a stale one.
- (void)confirmPack {
    const char *problem = clannad_ios_pack_check();
    if (problem == NULL) {
        self.pakReady = YES;
        self.pakState.text = @"✓ 已就绪";
    } else {
        self.pakReady = NO;
        self.pakState.text = [@"✗ " stringByAppendingString:[NSString stringWithUTF8String:problem]];
        TraceAppend([NSString stringWithFormat:@"pack rejected: %s", problem]);
        [self reveal];
    }
    [self refresh];
}

- (void)choosePack {
    if (self.pakBusy) return;
    TraceAppend(@"choose: presenting the pack picker");
    self.pickingPack = YES;
    // UTTypeItem picks files of any type: the pack has no registered one, and
    // greying out unknown extensions is the usual reason a picker looks empty.
    // `asCopy:NO` hands over a security-scoped URL instead of duplicating the
    // pack into a temporary inbox first.
    UIDocumentPickerViewController *picker =
        [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeItem] asCopy:NO];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    [(Host() ?: self) presentViewController:picker animated:YES completion:nil];
}

- (void)importPack:(NSURL *)url {
    if (self.pakBusy) return;
    self.pakBusy = YES;
    self.pakState.text = @"正在导入 standard.pak…";
    [self refresh];
    BOOL scoped = [url startAccessingSecurityScopedResource];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      NSFileManager *manager = NSFileManager.defaultManager;
      NSString *partial = [ClannadPackPath() stringByAppendingString:@".partial"];
      NSError *error = nil;
      [manager removeItemAtPath:partial error:nil];
      if (![manager createFileAtPath:partial contents:nil attributes:nil])
          error = [NSError errorWithDomain:NSPOSIXErrorDomain code:EIO userInfo:nil];
      NSFileHandle *output = error ? nil
                                   : [NSFileHandle fileHandleForWritingToURL:[NSURL fileURLWithPath:partial]
                                                                      error:&error];
      NSFileHandle *input = error ? nil : [NSFileHandle fileHandleForReadingFromURL:url error:&error];
      CC_SHA256_CTX hash;
      CC_SHA256_Init(&hash);
      unsigned long long copied = 0;
      while (!error) {
          @autoreleasepool {
              NSData *chunk = [input readDataUpToLength:4u << 20 error:&error];
              if (!chunk.length) break;
              if (output && ![output writeData:chunk error:&error]) break;
              CC_SHA256_Update(&hash, chunk.bytes, (CC_LONG)chunk.length);
              copied += chunk.length;
              if ((copied >> 20) % 256 == 0) {
                  unsigned long long mb = copied >> 20;
                  dispatch_async(dispatch_get_main_queue(), ^{
                    if (self.pakBusy)
                        self.pakState.text = [NSString stringWithFormat:@"正在导入 standard.pak… %llu MB", mb];
                  });
              }
          }
      }
      [input closeAndReturnError:nil];
      if (output && !error) [output synchronizeAndReturnError:&error];
      if (output) {
          NSError *closeError = nil;
          [output closeAndReturnError:&closeError];
          if (!error) error = closeError;
      }
      NSString *digest = [self finishHash:&hash];
      if (!error && ![digest isEqualToString:[NSString stringWithUTF8String:clannad_ios_pack_sha256()]])
          error = [NSError errorWithDomain:@"CLANNAD"
                                      code:1
                                  userInfo:@{NSLocalizedDescriptionKey:
                                                 @"文件不完整或与本次安装包不匹配，请选择同一次构建的 standard.pak。"}];
      if (!error && rename(partial.fileSystemRepresentation, ClannadPackPath().fileSystemRepresentation))
          error = [NSError errorWithDomain:NSPOSIXErrorDomain code:errno userInfo:nil];
      if (error) [manager removeItemAtPath:partial error:nil];
      if (!error) {
          PreparePack();
          [NSUserDefaults.standardUserDefaults setObject:PackStamp() forKey:StampKey];
      }
      if (scoped) [url stopAccessingSecurityScopedResource];
      dispatch_async(dispatch_get_main_queue(), ^{
        self.pakBusy = NO;
        if (error) {
            TraceAppend([NSString stringWithFormat:@"import: %@", error.localizedDescription]);
            self.pakReady = NO;
            self.pakState.text = [@"✗ " stringByAppendingString:error.localizedDescription];
            [self reveal];
            [self refresh];
            return;
        }
        [self confirmPack];
      });
    });
}

#pragma mark Original installation

/// Before the runtime exists there is nothing to verify audio against, so this
/// only reports what is on disk. The check itself runs on the next launch.
- (void)locateOriginal {
    NSURL *copy = CopiedInstall();
    if (copy) {
        [self adopt:copy detail:@"✓ 已找到「我的 iPad / CLANNAD」里的原版文件夹"];
        return;
    }
    NSURL *saved = SavedInstall();
    BOOL scoped = [saved startAccessingSecurityScopedResource];
    BOOL usable = ResolveInstall(saved) != nil;
    if (scoped) [saved stopAccessingSecurityScopedResource];
    if (usable) {
        self.folderReady = YES;
        self.folderState.text = @"◍ 沿用上次选择的文件夹（进入游戏时校验）";
    } else {
        self.folderReady = NO;
        self.folderState.text = @"✗ 还没有原版游戏文件夹";
    }
    [self refresh];
}

- (void)adopt:(NSURL *)url detail:(NSString *)detail {
    self.url = url;
    self.folderReady = YES;
    self.folderState.text = detail;
    [self refresh];
}

/// After the runtime is up: try the folder in Documents, then the one picked
/// last time, and only bother the player once both are ruled out.
- (void)findOriginal {
    NSMutableArray<NSURL *> *queue = [NSMutableArray new];
    NSURL *copy = CopiedInstall();
    if (copy) {
        TraceAppend([NSString stringWithFormat:@"found a copy at %@", copy.path]);
        [queue addObject:copy];
    }
    NSURL *saved = SavedInstall();
    if (saved && ![queue containsObject:saved]) [queue addObject:saved];
    self.queue = queue;
    self.attempt = 0;
    if (queue.count == 0) {
        self.folderState.text = @"✗ 把整个原版游戏文件夹放进「我的 iPad / CLANNAD」，再点下面的按钮。";
        [self refresh];
        return;
    }
    [self next];
}

- (void)next {
    if (self.attempt >= self.queue.count) {
        self.folderState.text = [@"✗ " stringByAppendingString:self.reason ?: @"请选择原版游戏安装目录。"];
        [self refresh];
        return;
    }
    [self check:self.queue[self.attempt++]];
}

- (void)check:(NSURL *)url {
    [self releaseFolder];
    url = RootOf(url);
    self.url = url;
    self.scoped = [url startAccessingSecurityScopedResource];
    self.folderBusy = YES;
    self.folderState.text = @"正在读取所选文件夹…";
    [self refresh];
    const char *path = url.fileSystemRepresentation;
    TraceAppend([NSString stringWithFormat:@"check: scoped=%d path=%@", (int)self.scoped,
                                           path ? [NSString stringWithUTF8String:path] : @"(null)"]);
    if (path == NULL) {
        [self fail:@"系统没有给出这个文件夹的本地路径，请重新选择。"];
        return;
    }
    clannad_ios_check_directory(path);
}

- (void)fail:(NSString *)message {
    self.reason = message;
    self.folderBusy = NO;
    TraceAppend([NSString stringWithFormat:@"failed: %@", message]);
    if (self.attempt < self.queue.count) {
        TraceAppend([NSString stringWithFormat:@"trying the next folder (%lu left)",
                                               (unsigned long)(self.queue.count - self.attempt)]);
        [self next];
        return;
    }
    self.folderState.text = [@"✗ " stringByAppendingString:message];
    [self reveal];
    [self refresh];
}

- (void)releaseFolder {
    if (self.scoped) [self.url stopAccessingSecurityScopedResource];
    self.scoped = NO;
    self.url = nil;
}

- (void)chooseFolder {
    if (self.folderBusy) return;
    TraceAppend(@"choose: presenting the folder picker");
    self.pickingPack = NO;
    UIDocumentPickerViewController *picker =
        [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeFolder] asCopy:NO];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    [(Host() ?: self) presentViewController:picker animated:YES completion:nil];
}

- (void)scanFolder {
    if (self.folderBusy) return;
    if (self.runtime) {
        [self findOriginal];
        return;
    }
    [self locateOriginal];
    if (!self.folderReady)
        self.folderState.text =
            @"✗ 没找到：在「文件」App 里打开「我的 iPad / CLANNAD」，把整个原版游戏文件夹拖进去，再点这里。";
}

#pragma mark Picker

- (void)documentPicker:(UIDocumentPickerViewController *)picker
    didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    TraceAppend([NSString stringWithFormat:@"picked: %lu url(s)", (unsigned long)urls.count]);
    for (NSURL *url in urls) TraceAppend([NSString stringWithFormat:@"picked: %@", url.absoluteString]);
    if (urls.firstObject == nil) {
        // iOS reports an empty array when it cannot materialise the item --
        // iCloud items that are not downloaded, or a share it cannot open.
        BOOL pack = self.pickingPack;
        [picker dismissViewControllerAnimated:YES
                                   completion:^{
                                     [self reveal];
                                     if (pack)
                                         self.pakState.text =
                                             @"✗ 系统没有把所选文件交给应用。先把文件复制到「我的 iPad」本机，再选择它。";
                                     else
                                         self.folderState.text =
                                             @"✗ 系统没有把所选文件夹交给应用。先把整个原版文件夹复制到「我的 iPad」本机，再选择它。";
                                   }];
        return;
    }
    if (self.pickingPack) {
        [self importPack:urls.firstObject];
        return;
    }
    if (self.runtime) {
        [self check:urls.firstObject];
        return;
    }
    // Only a bookmark outlives this sheet, so the folder has to stay readable
    // long enough to be inspected and recorded.
    NSURL *picked = urls.firstObject;
    BOOL scoped = [picked startAccessingSecurityScopedResource];
    NSURL *found = ResolveInstall(picked);
    if (found == nil) {
        if (scoped) [picked stopAccessingSecurityScopedResource];
        self.folderState.text = @"✗ 这个文件夹里没有 SEEN.TXT，请选择原版游戏的安装目录本身。";
        TraceAppend([NSString stringWithFormat:@"picked folder has no SEEN.TXT: %@", picked.path]);
        [self reveal];
        return;
    }
    SaveInstall(found);
    if (scoped) [picked stopAccessingSecurityScopedResource];
    [self adopt:found detail:@"✓ 已记录这个文件夹（进入游戏时校验）"];
}

- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)picker {
    TraceAppend(@"cancelled by the user");
    [picker dismissViewControllerAnimated:YES completion:nil];
}

#pragma mark Runtime callbacks

- (void)applyStatus:(NSString *)text state:(NSInteger)state {
    TraceAppend([NSString stringWithFormat:@"rust: state=%ld %@", (long)state, text]);
    if (state <= 0) self.folderState.text = text;
    if (state == 0) {
        self.folderBusy = YES;
        [self refresh];
        return;
    }
    if (state < 0) {
        [self releaseFolder];
        [NSUserDefaults.standardUserDefaults removeObjectForKey:BookmarkKey];
        [self fail:text];
        return;
    }
    self.folderBusy = NO;
    self.folderReady = YES;
    self.folderState.text = @"✓ 已就绪（音频已校验）";
    // The folder stays open: audio streams from it for the rest of the session.
    // A bookmark is what lets the next launch skip this screen entirely.
    if (self.url) SaveInstall(self.url);
    [self refresh];
    if (self.runtime) [self dismissViewControllerAnimated:YES completion:nil];
}

@end

#pragma mark - Entry points

bool clannad_ios_resource_prompt(void) {
    UIViewController *host = Host();
    if (host == nil || host.presentedViewController != nil || host.view.window == nil) return false;
    // The folder opened for the previous attempt is only needed while its audio
    // streams; a re-prompt means that run is over.
    [active releaseFolder];
    ClannadSetupController *wizard = [ClannadSetupController setupControllerInRuntime:YES];
    wizard.modalInPresentation = YES;
    wizard.modalPresentationStyle = UIModalPresentationFormSheet;
    wizard.preferredContentSize = CGSizeMake(560, 560);
    active = wizard;
    [host presentViewController:wizard animated:YES completion:nil];
    return true;
}

void clannad_ios_resource_status(int state, const char *text) {
    NSString *message = text ? [NSString stringWithUTF8String:text] : @"";
    dispatch_async(dispatch_get_main_queue(), ^{ [active applyStatus:message state:state]; });
}
