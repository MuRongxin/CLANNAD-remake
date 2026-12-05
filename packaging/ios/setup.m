// One wizard for the two halves a sideloaded build cannot ship with: the media
// pack and the player's own installation. Both belong in the same Documents
// folder, so a single screen covers them -- shown before the runtime starts
// when the pack is missing, and again after it when only the audio folder is.
#import "setup.h"

#import <CommonCrypto/CommonDigest.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <errno.h>
#include <stdio.h>
#include <sys/stat.h>

extern const char *clannad_ios_pack_sha256(void);
extern const char *clannad_ios_pack_check(void);
extern void clannad_ios_check_directory(const char *);

static NSString *const StampKey = @"verifiedPack";
static NSString *const ReadmeName = @"如何安装.txt";

#pragma mark - Documents

static void WriteReadme(NSString *documents) {
    NSFileManager *manager = NSFileManager.defaultManager;
    [manager removeItemAtPath:[documents stringByAppendingPathComponent:@"如何安装资源包.txt"] error:nil];
    NSString *path = [documents stringByAppendingPathComponent:ReadmeName];
    NSString *text =
        @"运行本游戏需要在本目录中准备好两项：\n"
        @"\n"
        @"1. standard.pak —— 与本次安装包同一次构建下载的资源包（约 3 GB）。\n"
        @"   资源包未变化时，可以沿用旧的。\n"
        @"2. 《CLANNAD》原版游戏文件夹 —— 整个目录原样复制进来，\n"
        @"   其中应有 bgm、koe、wav、mov 四个文件夹。\n"
        @"\n"
        @"资源包核验通过并找到原版文件夹后，请按提示重新打开游戏。原版资源核验通过后会自动进入游戏。\n"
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
        // The runtime can append its full diagnostic report from a worker thread.
        FILE *log = fopen(TraceFile.fileSystemRepresentation, "a");
        if (log) {
            fprintf(log, "%s\n", line.UTF8String);
            fclose(log);
        }
    });
}

/// A pill shaped label with real padding: a bare UILabel clips its rounded
/// background against the glyphs.
@interface SetupTag : UILabel
@end

@implementation SetupTag
- (void)drawTextInRect:(CGRect)rect {
    [super drawTextInRect:UIEdgeInsetsInsetRect(rect, UIEdgeInsetsMake(3, 9, 3, 9))];
}
- (CGSize)intrinsicContentSize {
    CGSize size = [super intrinsicContentSize];
    return CGSizeMake(size.width + 18, size.height + 6);
}
@end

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
@property(nonatomic, strong) UILabel *pakBadge;
@property(nonatomic, strong) UILabel *folderBadge;
@property(nonatomic, strong) UILabel *pakTag;
@property(nonatomic, strong) UILabel *folderTag;
@property(nonatomic, strong) UILabel *progress;
@property(nonatomic, strong) UILabel *footer;
@property(nonatomic, strong) UIView *pakCard;
@property(nonatomic, strong) UIView *folderCard;
@property(nonatomic, strong) UIView *footerBox;
@property(nonatomic, strong) UIImageView *footerIcon;
@property(nonatomic, strong) UIButton *pakButton;
@property(nonatomic, strong) UIButton *scanButton;
@property(nonatomic, strong) UIStackView *logBox;
@property(nonatomic, strong) NSURL *url;
@property(nonatomic) BOOL scoped;
@property(nonatomic) BOOL pakReady;
@property(nonatomic) BOOL folderReady;
@property(nonatomic) BOOL pakBusy;
@property(nonatomic) BOOL folderBusy;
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

/// One accent for the whole sheet: the wizard's job is to read as a route, not
/// as a settings page, so badges, arrows and buttons all share a hue.
static UIColor *Accent(void) {
    return [UIColor colorWithDynamicProvider:^UIColor *(UITraitCollection *traits) {
      return traits.userInterfaceStyle == UIUserInterfaceStyleDark
                 ? [UIColor colorWithRed:0.44 green:0.66 blue:1.00 alpha:1.0]
                 : [UIColor colorWithRed:0.15 green:0.42 blue:0.90 alpha:1.0];
    }];
}

/// The status lines double as the state machine: every failure starts with ✗.
static BOOL IsFailure(NSString *text) { return [text hasPrefix:@"✗"]; }

static UILabel *Line(NSString *text, UIFontTextStyle style, UIColor *color) {
    UILabel *label = [UILabel new];
    label.text = text;
    label.font = [UIFont preferredFontForTextStyle:style];
    label.textColor = color;
    label.numberOfLines = 0;
    return label;
}

static UILabel *Tag(void) {
    SetupTag *tag = [SetupTag new];
    tag.font = [UIFont preferredFontForTextStyle:UIFontTextStyleCaption2];
    tag.textAlignment = NSTextAlignmentCenter;
    tag.layer.cornerRadius = 11;
    tag.clipsToBounds = YES;
    [tag setContentHuggingPriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisHorizontal];
    [tag setContentCompressionResistancePriority:UILayoutPriorityRequired
                                         forAxis:UILayoutConstraintAxisHorizontal];
    return tag;
}

/// The numbered disc at the head of each step. It shows the number until the
/// step is done, then a tick.
static UILabel *Badge(void) {
    UILabel *badge = [UILabel new];
    badge.font = [UIFont systemFontOfSize:16 weight:UIFontWeightBold];
    badge.textColor = UIColor.whiteColor;
    badge.textAlignment = NSTextAlignmentCenter;
    badge.layer.cornerRadius = 18;
    badge.clipsToBounds = YES;
    [badge.widthAnchor constraintEqualToConstant:36].active = YES;
    [badge.heightAnchor constraintEqualToConstant:36].active = YES;
    return badge;
}

static UIButton *Filled(NSString *title, NSString *symbol, id target, SEL action) {
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    UIButtonConfiguration *config = [UIButtonConfiguration filledButtonConfiguration];
    config.title = title;
    config.image = [UIImage systemImageNamed:symbol];
    config.imagePadding = 7;
    config.cornerStyle = UIButtonConfigurationCornerStyleMedium;
    config.baseBackgroundColor = Accent();
    config.baseForegroundColor = UIColor.whiteColor;
    config.contentInsets = NSDirectionalEdgeInsetsMake(11, 16, 11, 16);
    button.configuration = config;
    [button addTarget:target action:action forControlEvents:UIControlEventTouchUpInside];
    return button;
}

static UIButton *Tinted(NSString *title, NSString *symbol, id target, SEL action) {
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    UIButtonConfiguration *config = [UIButtonConfiguration tintedButtonConfiguration];
    config.title = title;
    config.image = [UIImage systemImageNamed:symbol];
    config.imagePadding = 7;
    config.cornerStyle = UIButtonConfigurationCornerStyleMedium;
    config.baseBackgroundColor = [Accent() colorWithAlphaComponent:0.12];
    config.baseForegroundColor = Accent();
    config.contentInsets = NSDirectionalEdgeInsetsMake(10, 14, 10, 14);
    button.configuration = config;
    [button addTarget:target action:action forControlEvents:UIControlEventTouchUpInside];
    return button;
}

/// Between the cards: the arrow lines up with the badges, so the two steps
/// read as one column rather than as two unrelated boxes.
static UIView *Connector(void) {
    UIView *rail = [UIView new];
    [rail.heightAnchor constraintEqualToConstant:32].active = YES;
    UIImageView *arrow = [[UIImageView alloc] initWithImage:[UIImage systemImageNamed:@"arrow.down"]];
    arrow.tintColor = [Accent() colorWithAlphaComponent:0.5];
    arrow.contentMode = UIViewContentModeScaleAspectFit;
    arrow.translatesAutoresizingMaskIntoConstraints = NO;
    [rail addSubview:arrow];
    [NSLayoutConstraint activateConstraints:@[
        [arrow.centerXAnchor constraintEqualToAnchor:rail.leadingAnchor constant:32],
        [arrow.centerYAnchor constraintEqualToAnchor:rail.centerYAnchor],
        [arrow.widthAnchor constraintEqualToConstant:18],
        [arrow.heightAnchor constraintEqualToConstant:20],
    ]];
    return rail;
}

/// Padding, rounded corners, a border. The border is repainted from refresh so
/// it follows each step's state.
static UIView *Card(UIStackView *content) {
    UIView *card = [UIView new];
    card.backgroundColor = UIColor.secondarySystemBackgroundColor;
    card.layer.cornerRadius = 16;
    card.layer.borderWidth = 1;
    [card addSubview:content];
    content.translatesAutoresizingMaskIntoConstraints = NO;
    [NSLayoutConstraint activateConstraints:@[
        [content.topAnchor constraintEqualToAnchor:card.topAnchor constant:14],
        [content.bottomAnchor constraintEqualToAnchor:card.bottomAnchor constant:-14],
        [content.leadingAnchor constraintEqualToAnchor:card.leadingAnchor constant:14],
        [content.trailingAnchor constraintEqualToAnchor:card.trailingAnchor constant:-14],
    ]];
    return card;
}

/// Badge, title with its status line, and the state pill: one skeleton for
/// both steps.
static UIStackView *StepHead(UILabel *badge, NSString *title, UILabel *state, UILabel *tag) {
    UIStackView *words =
        [[UIStackView alloc] initWithArrangedSubviews:@[Line(title, UIFontTextStyleHeadline,
                                                             UIColor.labelColor),
                                                        state]];
    words.axis = UILayoutConstraintAxisVertical;
    words.spacing = 4;
    UIStackView *row = [[UIStackView alloc] initWithArrangedSubviews:@[badge, words, tag]];
    row.axis = UILayoutConstraintAxisHorizontal;
    row.alignment = UIStackViewAlignmentCenter;
    row.spacing = 12;
    return row;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;

    UIImageView *mark =
        [[UIImageView alloc] initWithImage:[UIImage systemImageNamed:@"gamecontroller.fill"]];
    mark.tintColor = Accent();
    mark.contentMode = UIViewContentModeScaleAspectFit;
    [mark.widthAnchor constraintEqualToConstant:26].active = YES;
    [mark.heightAnchor constraintEqualToConstant:26].active = YES;
    UILabel *title = Line(@"准备游戏数据", UIFontTextStyleTitle2, UIColor.labelColor);
    UIStackView *hero = [[UIStackView alloc] initWithArrangedSubviews:@[mark, title]];
    hero.axis = UILayoutConstraintAxisHorizontal;
    hero.alignment = UIStackViewAlignmentCenter;
    hero.spacing = 10;

    UILabel *lead = Line(@"重制版只附带程序，游戏内容由下面两项组成。两项都完成后才能进入游戏。",
                         UIFontTextStyleSubheadline, UIColor.secondaryLabelColor);
    self.progress = Line(@"", UIFontTextStyleCaption1, Accent());

    // Step one: the media pack.
    self.pakBadge = Badge();
    self.pakState = Line(@"", UIFontTextStyleCallout, UIColor.secondaryLabelColor);
    self.pakTag = Tag();
    UIStackView *pakHead = StepHead(self.pakBadge, @"资源包 standard.pak", self.pakState, self.pakTag);
    self.pakButton = Filled(@"选择 standard.pak", @"square.and.arrow.down", self, @selector(choosePack));
    UILabel *pakHint = Line(@"选择与本次安装包同一次构建提供的 standard.pak。"
                             "也可以先用「文件」App 直接放进本应用的文件夹。",
                            UIFontTextStyleCaption1, UIColor.tertiaryLabelColor);
    UIStackView *pakBody =
        [[UIStackView alloc] initWithArrangedSubviews:@[pakHead, self.pakButton, pakHint]];
    pakBody.axis = UILayoutConstraintAxisVertical;
    pakBody.spacing = 12;
    [pakBody setCustomSpacing:6 afterView:pakHead];
    self.pakCard = Card(pakBody);

    // Step two: the original installation, the only source of audio.
    self.folderBadge = Badge();
    self.folderState = Line(@"", UIFontTextStyleCallout, UIColor.secondaryLabelColor);
    self.folderTag = Tag();
    UIStackView *folderHead =
        StepHead(self.folderBadge, @"《CLANNAD》原版游戏文件夹", self.folderState, self.folderTag);
    self.scanButton = Tinted(@"重新扫描原版文件夹", @"arrow.clockwise", self, @selector(scanFolder));
    UILabel *folderHint =
        Line(@"在「文件」App 中打开「我的 iPad / CLANNAD」，把整个原版游戏目录原样复制进来"
              "（其中应有 bgm、koe、wav、mov 四个文件夹），再点上方按钮。",
             UIFontTextStyleCaption1, UIColor.tertiaryLabelColor);
    UIStackView *folderBody =
        [[UIStackView alloc] initWithArrangedSubviews:@[folderHead, self.scanButton, folderHint]];
    folderBody.axis = UILayoutConstraintAxisVertical;
    folderBody.spacing = 12;
    [folderBody setCustomSpacing:6 afterView:folderHead];
    self.folderCard = Card(folderBody);

    // The verdict sits in a tinted banner: green once both steps pass.
    self.footerIcon =
        [[UIImageView alloc] initWithImage:[UIImage systemImageNamed:@"info.circle.fill"]];
    self.footerIcon.contentMode = UIViewContentModeScaleAspectFit;
    [self.footerIcon.widthAnchor constraintEqualToConstant:18].active = YES;
    [self.footerIcon.heightAnchor constraintEqualToConstant:18].active = YES;
    self.footer = Line(@"", UIFontTextStyleFootnote, UIColor.secondaryLabelColor);
    UIStackView *footerRow =
        [[UIStackView alloc] initWithArrangedSubviews:@[self.footerIcon, self.footer]];
    footerRow.axis = UILayoutConstraintAxisHorizontal;
    footerRow.alignment = UIStackViewAlignmentCenter;
    footerRow.spacing = 8;
    self.footerBox = [UIView new];
    self.footerBox.layer.cornerRadius = 12;
    [self.footerBox addSubview:footerRow];
    footerRow.translatesAutoresizingMaskIntoConstraints = NO;
    [NSLayoutConstraint activateConstraints:@[
        [footerRow.topAnchor constraintEqualToAnchor:self.footerBox.topAnchor constant:11],
        [footerRow.bottomAnchor constraintEqualToAnchor:self.footerBox.bottomAnchor constant:-11],
        [footerRow.leadingAnchor constraintEqualToAnchor:self.footerBox.leadingAnchor constant:13],
        [footerRow.trailingAnchor constraintEqualToAnchor:self.footerBox.trailingAnchor constant:-13],
    ]];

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

    UIView *connector = Connector();
    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:@[
        hero, lead, self.progress, self.pakCard, connector, self.folderCard, self.footerBox,
        self.logBox
    ]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 10;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [stack setCustomSpacing:6 afterView:hero];
    [stack setCustomSpacing:18 afterView:lead];
    [stack setCustomSpacing:22 afterView:self.progress];
    [stack setCustomSpacing:0 afterView:self.pakCard];
    [stack setCustomSpacing:0 afterView:connector];
    [stack setCustomSpacing:22 afterView:self.folderCard];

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

- (void)traitCollectionDidChange:(UITraitCollection *)previous {
    [super traitCollectionDidChange:previous];
    // Layer colours do not resolve dynamically: repaint after a light/dark switch.
    if (self.footer == nil) return;
    if (previous == nil || previous.userInterfaceStyle != self.traitCollection.userInterfaceStyle)
        [self refresh];
}

- (void)paintBadge:(UILabel *)badge
               tag:(UILabel *)tag
              card:(UIView *)card
            number:(NSString *)number
             ready:(BOOL)ready
              busy:(BOOL)busy
            failed:(BOOL)failed {
    UIColor *color;
    NSString *mark;
    NSString *label;
    if (ready) {
        color = UIColor.systemGreenColor;
        mark = @"✓";
        label = @"已完成";
    } else if (failed) {
        color = UIColor.systemRedColor;
        mark = @"!";
        label = @"需要处理";
    } else if (busy) {
        color = Accent();
        mark = number;
        label = @"进行中";
    } else {
        color = Accent();
        mark = number;
        label = @"待处理";
    }
    badge.text = mark;
    badge.backgroundColor = color;
    tag.text = label;
    tag.textColor = color;
    tag.backgroundColor = [color colorWithAlphaComponent:0.14];
    card.layer.borderColor = [color colorWithAlphaComponent:(ready || failed ? 0.6 : 0.28)].CGColor;
    card.layer.borderWidth = ready || failed ? 1.5 : 1;
}

- (void)refresh {
    BOOL ready = self.pakReady && self.folderReady;
    BOOL located = !self.runtime && self.url != nil;
    self.pakButton.hidden = self.runtime || self.pakReady;
    self.pakButton.enabled = !self.pakBusy;
    self.scanButton.enabled = !self.folderBusy;

    [self paintBadge:self.pakBadge
                 tag:self.pakTag
                card:self.pakCard
              number:@"1"
               ready:self.pakReady
                busy:self.pakBusy
              failed:IsFailure(self.pakState.text)];
    [self paintBadge:self.folderBadge
                 tag:self.folderTag
                card:self.folderCard
              number:@"2"
               ready:self.folderReady
                busy:self.folderBusy
              failed:IsFailure(self.folderState.text)];
    if (located) self.folderTag.text = @"待核验";

    self.progress.text =
        ready ? @"✓ 两项都已就绪"
              : [NSString stringWithFormat:@"已完成 %lu / 2 项",
                                           (unsigned long)((self.pakReady ? 1 : 0) +
                                                           (self.folderReady ? 1 : 0))];
    self.progress.textColor = ready ? UIColor.systemGreenColor : Accent();

    UIColor *tint = Accent();
    if (ready) {
        self.footer.text = @"原版资源通过核验，正在进入游戏…";
        self.footerIcon.image = [UIImage systemImageNamed:@"checkmark.seal.fill"];
        tint = UIColor.systemGreenColor;
    } else if (self.pakReady && located) {
        self.footer.text = @"请从后台关闭 CLANNAD，再重新打开以核验原版资源。";
        self.footerIcon.image = [UIImage systemImageNamed:@"arrow.clockwise"];
    } else if (self.runtime) {
        self.footer.text = @"核验通过后会自动进入游戏。";
        self.footerIcon.image = [UIImage systemImageNamed:@"info.circle.fill"];
    } else {
        self.footer.text = @"两项都就绪后即可开始游戏。";
        self.footerIcon.image = [UIImage systemImageNamed:@"info.circle.fill"];
    }
    self.footerIcon.tintColor = tint;
    self.footerBox.backgroundColor = [tint colorWithAlphaComponent:0.10];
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
    BOOL scoped = [url startAccessingSecurityScopedResource];
    struct stat selected, installed;
    if (url.isFileURL && stat(url.fileSystemRepresentation, &selected) == 0 &&
        stat(ClannadPackPath().fileSystemRepresentation, &installed) == 0 &&
        selected.st_dev == installed.st_dev && selected.st_ino == installed.st_ino) {
        if (scoped) [url stopAccessingSecurityScopedResource];
        [self verifyPack];
        return;
    }
    self.pakBusy = YES;
    self.pakState.text = @"正在导入 standard.pak…";
    [self refresh];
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
    self.url = CopiedInstall();
    self.folderState.text = self.url ? @"已找到原版文件夹，等待核验资源。"
                                     : @"✗ 请把原版游戏文件夹复制到「我的 iPad / CLANNAD」，再点重新扫描。";
    [self refresh];
}

/// After the runtime is up: try the folder in Documents and only bother the
/// player once that is ruled out. A folder outside Documents is no longer
/// offered: the system picker never returned it usable on this platform.
- (void)findOriginal {
    NSMutableArray<NSURL *> *queue = [NSMutableArray new];
    NSURL *copy = CopiedInstall();
    if (copy) {
        TraceAppend([NSString stringWithFormat:@"found a copy at %@", copy.path]);
        [queue addObject:copy];
    }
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

- (void)scanFolder {
    if (self.folderBusy) return;
    if (self.runtime) {
        [self findOriginal];
        return;
    }
    if (!self.pakBusy && !self.pakReady) [self verifyPack];
    [self locateOriginal];
}

#pragma mark Picker

- (void)documentPicker:(UIDocumentPickerViewController *)picker
    didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    TraceAppend([NSString stringWithFormat:@"picked: %lu url(s)", (unsigned long)urls.count]);
    for (NSURL *url in urls) TraceAppend([NSString stringWithFormat:@"picked: %@", url.absoluteString]);
    if (urls.firstObject == nil) {
        // iOS reports an empty array when it cannot materialise the item --
        // iCloud items that are not downloaded, or a share it cannot open.
        [picker dismissViewControllerAnimated:YES
                                   completion:^{
                                     [self reveal];
                                     self.pakState.text =
                                         @"✗ 系统没有把所选文件交给应用。先把文件复制到「我的 iPad」本机，再选择它。";
                                     [self refresh];
                                   }];
        return;
    }
    [self importPack:urls.firstObject];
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
        [self fail:text];
        return;
    }
    self.folderBusy = NO;
    self.folderReady = YES;
    self.folderState.text = @"✓ 已就绪（音频已校验）";
    // The folder stays open for the session: audio streams from it while the
    // player continues. A fresh launch rescans Documents instead.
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
