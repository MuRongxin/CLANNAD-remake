#include <stdbool.h>
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

extern void clannad_ios_check_directory(const char *);
static NSString *const Bookmark = @"CLANNADOriginalDirectory";

// The same lines go to Documents/ios-resource.log. A directory the system
// refuses to hand over looks exactly like a dead button, and a sideloaded
// build has no reachable device log, so the evidence has to sit on screen.
static NSMutableString *Trace;
static UITextView *TraceView;
static NSString *TraceFile;

static void TraceInit(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        Trace = [NSMutableString new];
        NSString *documents =
            NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
        TraceFile = [documents stringByAppendingPathComponent:@"ios-resource.log"];
        [@"" writeToFile:TraceFile atomically:YES encoding:NSUTF8StringEncoding error:nil];
    });
}

static void TraceAppend(NSString *line) {
    TraceInit();
    NSLog(@"[clannad-resource] %@", line);
    dispatch_async(dispatch_get_main_queue(), ^{
        [Trace appendFormat:@"%@\n", line];
        TraceView.text = Trace;
        [TraceView scrollRangeToVisible:NSMakeRange(TraceView.text.length, 0)];
        NSFileHandle *handle = [NSFileHandle fileHandleForWritingAtPath:TraceFile];
        [handle seekToEndOfFile];
        [handle writeData:[[line stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding]];
        [handle closeFile];
    });
}

static NSString *Documents(void) {
    return NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
}

// A copy inside the app's own Documents needs no picker and no security scope,
// which makes it both the fastest path and the way out when the system will
// not hand a folder over at all.
static NSURL *CopiedInstall(void) {
    NSFileManager *manager = NSFileManager.defaultManager;
    NSString *documents = Documents();
    NSMutableArray<NSURL *> *candidates = [NSMutableArray new];
    for (NSString *name in [manager contentsOfDirectoryAtPath:documents error:nil] ?: @[]) {
        if ([name isEqualToString:@"saves"] || [name.pathExtension isEqualToString:@"pak"]) continue;
        NSURL *url = [NSURL fileURLWithPath:[documents stringByAppendingPathComponent:name]];
        if ([manager fileExistsAtPath:url.path isDirectory:NULL]) [candidates addObject:url];
    }
    // Players copy the game folder as it is, so look one level deeper too:
    // Documents/CLANNAD/CLANNAD and Documents/CLANNAD are both common.
    for (NSURL *folder in candidates.copy) {
        for (NSString *name in [manager contentsOfDirectoryAtPath:folder.path error:nil] ?: @[]) {
            NSURL *url = [folder URLByAppendingPathComponent:name];
            if ([manager fileExistsAtPath:url.path isDirectory:NULL]) [candidates addObject:url];
        }
    }
    for (NSURL *candidate in candidates) {
        if ([candidate.lastPathComponent isEqualToString:@"saves"]) continue;
        for (NSString *marker in @[@"SEEN.TXT", @"seen.txt", @"Seen.txt"]) {
            if ([manager fileExistsAtPath:[candidate.path stringByAppendingPathComponent:marker]])
                return candidate;
        }
    }
    return nil;
}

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

@interface OriginalDirectory : UIViewController <UIDocumentPickerDelegate>
@property(nonatomic,strong) NSURL *url;
@property(nonatomic) BOOL scoped;
@property(nonatomic,strong) UIButton *pick;
@property(nonatomic,strong) UIButton *local;
@property(nonatomic,strong) UILabel *status;
@property(nonatomic) BOOL checking;
// Folders to try without asking, in order: the copy in Documents, then the one
// picked last time. A failure moves to the next one before bothering the user.
@property(nonatomic,copy) NSArray<NSURL *> *queue;
@property(nonatomic) NSUInteger attempt;
@property(nonatomic,copy) NSString *reason;
- (void)begin;
- (void)next;
- (void)check:(NSURL *)url;
- (void)fail:(NSString *)message;
- (void)releaseDirectory;
- (void)retry:(NSString *)message;
- (void)useCopy;
@end

@implementation OriginalDirectory
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    UILabel *title = [UILabel new];
    title.text = @"请选择原版游戏安装目录";
    title.font = [UIFont preferredFontForTextStyle:UIFontTextStyleTitle2];
    title.numberOfLines = 0;
    self.status = [UILabel new];
    self.status.text = @"推荐：把整个原版游戏文件夹放进「文件」App 的「我的 iPad / CLANNAD」，会自动导入；也可以直接选文件夹。";
    self.status.numberOfLines = 0;
    self.status.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
    self.pick = [UIButton buttonWithType:UIButtonTypeSystem];
    [self.pick setTitle:@"选择文件夹" forState:UIControlStateNormal];
    [self.pick addTarget:self action:@selector(choose) forControlEvents:UIControlEventTouchUpInside];
    self.local = [UIButton buttonWithType:UIButtonTypeSystem];
    [self.local setTitle:@"重新扫描「文件」App 中的 CLANNAD 文件夹" forState:UIControlStateNormal];
    [self.local addTarget:self action:@selector(useCopy) forControlEvents:UIControlEventTouchUpInside];
    TraceView = [UITextView new];
    TraceView.editable = NO;
    TraceView.scrollEnabled = YES;
    TraceView.font = [UIFont monospacedSystemFontOfSize:10 weight:UIFontWeightRegular];
    TraceView.textColor = UIColor.secondaryLabelColor;
    TraceView.backgroundColor = UIColor.secondarySystemBackgroundColor;
    TraceView.layer.cornerRadius = 8;
    TraceView.text = Trace ?: @"";
    [TraceView.heightAnchor constraintEqualToConstant:150].active = YES;
    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:
        @[title, self.status, self.pick, self.local, TraceView]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 14;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:stack];
    UILayoutGuide *guide = self.view.layoutMarginsGuide;
    [NSLayoutConstraint activateConstraints:@[
        [stack.leadingAnchor constraintEqualToAnchor:guide.leadingAnchor constant:8],
        [stack.trailingAnchor constraintEqualToAnchor:guide.trailingAnchor constant:-8],
        [stack.centerYAnchor constraintEqualToAnchor:self.view.safeAreaLayoutGuide.centerYAnchor],
        [self.pick.heightAnchor constraintGreaterThanOrEqualToConstant:44],
        [self.local.heightAnchor constraintGreaterThanOrEqualToConstant:44],
    ]];
}
- (void)begin {
    NSMutableArray<NSURL *> *queue = [NSMutableArray new];
    NSURL *copy = CopiedInstall();
    if (copy) {
        TraceAppend([NSString stringWithFormat:@"begin: found a copy at %@", copy.path]);
        [queue addObject:copy];
    }
    NSData *data = [NSUserDefaults.standardUserDefaults dataForKey:Bookmark];
    BOOL stale = NO;
    NSURL *saved = data ? [NSURL URLByResolvingBookmarkData:data options:0 relativeToURL:nil
                         bookmarkDataIsStale:&stale error:nil] : nil;
    TraceAppend([NSString stringWithFormat:@"begin: bookmark stale=%d resolved=%d copy=%d",
                 (int)stale, saved != nil, copy != nil]);
    if (saved && ![queue containsObject:saved]) [queue addObject:saved];
    self.queue = queue;
    self.attempt = 0;
    if (queue.count == 0) {
        [self retry:@"把整个原版游戏文件夹放进「文件」App 的「我的 iPad / CLANNAD」，再点下面的按钮。"];
        return;
    }
    [self next];
}
- (void)next {
    if (self.attempt >= self.queue.count) {
        [self retry:self.reason ?: @"请选择原版游戏安装目录。"];
        return;
    }
    NSURL *url = self.queue[self.attempt++];
    [self check:url];
}
- (void)choose {
    if (self.checking) return;
    TraceAppend(@"choose: presenting the folder picker");
    UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc]
        initForOpeningContentTypes:@[UTTypeFolder] asCopy:NO];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    [(Host() ?: self) presentViewController:picker animated:YES completion:^{
        TraceAppend(@"choose: picker presented");
    }];
}
- (void)useCopy {
    if (self.checking) return;
    NSURL *found = CopiedInstall();
    if (found == nil) {
        [self retry:@"没找到：在「文件」App 里打开「我的 iPad / CLANNAD」，把整个原版游戏文件夹拖进去，再点这里。"];
        return;
    }
    TraceAppend([NSString stringWithFormat:@"useCopy: %@", found.path]);
    self.queue = @[found];
    self.attempt = 1;
    [self check:found];
}
- (void)releaseDirectory {
    if (self.scoped) [self.url stopAccessingSecurityScopedResource];
    self.scoped = NO;
    self.url = nil;
}
// Back to the waiting state, with the reason spelled out: an empty selection
// or an unreadable folder otherwise looks like nothing happened at all.
- (void)retry:(NSString *)message {
    self.checking = NO;
    self.pick.enabled = YES;
    self.local.enabled = YES;
    self.status.text = message;
    TraceAppend([NSString stringWithFormat:@"retry: %@", message]);
}
- (void)fail:(NSString *)message {
    self.reason = message;
    TraceAppend([NSString stringWithFormat:@"failed: %@", message]);
    if (self.attempt < self.queue.count) {
        TraceAppend([NSString stringWithFormat:@"trying the next folder (%lu left)",
                     (unsigned long)(self.queue.count - self.attempt)]);
        [self next];
        return;
    }
    [self retry:message];
}
- (void)check:(NSURL *)url {
    [self releaseDirectory];
    self.url = url;
    self.scoped = [url startAccessingSecurityScopedResource];
    self.checking = YES;
    self.pick.enabled = NO;
    self.local.enabled = NO;
    self.status.text = @"正在读取所选文件夹…";
    const char *path = url.fileSystemRepresentation;
    TraceAppend([NSString stringWithFormat:@"check: scoped=%d path=%@",
        (int)self.scoped, path ? [NSString stringWithUTF8String:path] : @"(null)"]);
    if (path == NULL) {
        [self fail:@"系统没有给出这个文件夹的本地路径，请重新选择。"];
        return;
    }
    clannad_ios_check_directory(path);
}
- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    TraceAppend([NSString stringWithFormat:@"picked: %lu url(s)", (unsigned long)urls.count]);
    for (NSURL *url in urls) TraceAppend([NSString stringWithFormat:@"picked: %@", url.absoluteString]);
    if (urls.firstObject == nil) {
        // iOS reports an empty array when it cannot materialise the folder --
        // iCloud items that are not downloaded, or a share it cannot open.
        [picker dismissViewControllerAnimated:YES completion:^{
            [self retry:@"系统没有把所选文件夹交给应用。请先把整个原版文件夹复制到「我的 iPad」本机，再选择它。"];
        }];
        return;
    }
    [self check:urls.firstObject];
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)picker {
    TraceAppend(@"cancelled by the user");
    [picker dismissViewControllerAnimated:YES completion:^{
        [self retry:@"请选择已复制到 iPad 的原版游戏文件夹。"];
    }];
}
@end

// Keep the scoped directory open after the sheet closes. Audio is streamed during play.
static OriginalDirectory *directory;
bool clannad_ios_resource_prompt(void) {
    // Called on the UIKit thread following a presented frame.
    UIViewController *host = nil;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows)
            if (window.isKeyWindow) host = window.rootViewController;
    }
    if (!host || host.presentedViewController || !host.view.window) return false;
    [directory releaseDirectory];
    directory = [OriginalDirectory new];
    directory.modalInPresentation = YES;
    directory.modalPresentationStyle = UIModalPresentationFormSheet;
    directory.preferredContentSize = CGSizeMake(560, 440);
    [host presentViewController:directory animated:YES completion:^{
        // Nothing to tap when the folder is already in Documents: the sheet is
        // only there to show the check and, if it fails, the reason.
        [directory begin];
    }];
    return true;
}

void clannad_ios_resource_status(int state, const char *text) {
    NSString *message = [NSString stringWithUTF8String:text];
    dispatch_async(dispatch_get_main_queue(), ^{
        TraceAppend([NSString stringWithFormat:@"rust: state=%d %@", state, message]);
        if (directory == nil) return;
        if (state <= 0) directory.status.text = message;
        if (state == 0) return;
        if (state < 0) {
            [directory releaseDirectory];
            [NSUserDefaults.standardUserDefaults removeObjectForKey:Bookmark];
            [directory fail:message];
            return;
        }
        NSData *bookmark = [directory.url bookmarkDataWithOptions:NSURLBookmarkCreationMinimalBookmark
                           includingResourceValuesForKeys:nil relativeToURL:nil error:nil];
        if (bookmark) [NSUserDefaults.standardUserDefaults setObject:bookmark forKey:Bookmark];
        [directory dismissViewControllerAnimated:YES completion:nil];
    });
}
