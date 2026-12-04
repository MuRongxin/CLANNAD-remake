// Minimal UIKit host for the Rust runtime.
//
// winit owns the event loop and calls UIApplicationMain itself, so this file
// only prepares the process: media pack bookkeeping, audio session, safe-area
// plumbing, a way to import the pack from inside the app, and the UIScene
// lifecycle that the iOS 27 SDK requires.
#import <AVFoundation/AVFoundation.h>
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/runtime.h>
#include <stdlib.h>

extern void clannad_ios_start(void);

static NSString *DocumentsDirectory(void) {
    static NSString *cached;
    if (cached != nil) return cached;
    NSString *path = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
    NSFileManager *manager = NSFileManager.defaultManager;
    if (![manager fileExistsAtPath:path]) {
        [manager createDirectoryAtPath:path
           withIntermediateDirectories:YES
                            attributes:nil
                                 error:nil];
    }
    // The folder only shows up in the Files app once it exists, and a re-signed
    // build does not always keep UIFileSharingEnabled, so the app creates the
    // folder and the instructions itself.
    NSString *readme = [path stringByAppendingPathComponent:@"如何安装资源包.txt"];
    if (![manager fileExistsAtPath:readme]) {
        NSString *text =
            @"standard.pak（约 4.4 GB）放进这个文件夹，游戏就能启动。\n\n"
            @"方法一（推荐）：打开 CLANNAD，点「选择 standard.pak」，\n"
            @"在文件选择器里找到它，游戏会自己拷进来。\n\n"
            @"方法二：用数据线连接 iPad 和电脑，在 Finder 的「文件」标签页里\n"
            @"把 standard.pak 拖进 CLANNAD 文件夹。\n\n"
            @"存档在 saves 文件夹里，可以直接拷进拷出。\n";
        [text writeToFile:readme atomically:YES encoding:NSUTF8StringEncoding error:nil];
    }
    cached = path;
    return path;
}

static NSString *PackPath(void) {
    return [DocumentsDirectory() stringByAppendingPathComponent:@"standard.pak"];
}

/// Backup exclusion and protection class, for the pack that just arrived.
static void PreparePack(void) {
    NSString *path = PackPath();
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return;
    NSURL *url = [NSURL fileURLWithPath:path];
    // 4.4 GB must stay out of iCloud backups, and the pack is read immediately at
    // launch, before the device is necessarily unlocked.
    [url setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:nil];
    [NSFileManager.defaultManager setAttributes:@{NSFileProtectionKey: NSFileProtectionNone}
                                   ofItemAtPath:path
                                          error:nil];
}

static UIWindow *KeyWindow(void) {
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows) {
            if (window.isKeyWindow) return window;
        }
    }
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        UIWindow *window = ((UIWindowScene *)scene).windows.firstObject;
        if (window != nil) return window;
    }
    return nil;
}

/// Safe area in physical pixels, left/top/right/bottom.
void clannad_ios_insets(double *out) {
    out[0] = out[1] = out[2] = out[3] = 0;
    UIWindow *window = KeyWindow();
    if (window == nil) return;
    UIEdgeInsets insets = window.safeAreaInsets;
    CGFloat scale = window.windowScene.screen.scale;
    if (scale <= 0) scale = window.screen.scale;
    out[0] = insets.left * scale;
    out[1] = insets.top * scale;
    out[2] = insets.right * scale;
    out[3] = insets.bottom * scale;
}

// winit creates its UIWindow with initWithFrame:, which leaves windowScene nil.
// Apps built with the iOS 26+ SDK are required to adopt scenes, and a window
// without a scene is never displayed, so attach it right before it is shown.
static void (*clannad_make_key_and_visible)(id, SEL);
static void ClannadMakeKeyAndVisible(UIWindow *window, SEL selector) {
    if (window.windowScene == nil) {
        for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
            if (![scene isKindOfClass:UIWindowScene.class]) continue;
            window.windowScene = (UIWindowScene *)scene;
            break;
        }
    }
    clannad_make_key_and_visible(window, selector);
}

static void InstallSceneShim(void) {
    Method method = class_getInstanceMethod(UIWindow.class, @selector(makeKeyAndVisible));
    clannad_make_key_and_visible = (void (*)(id, SEL))method_getImplementation(method);
    method_setImplementation(method, (IMP)ClannadMakeKeyAndVisible);
}

static void ConfigureAudioSession(void) {
    AVAudioSession *session = AVAudioSession.sharedInstance;
    // A visual novel keeps playing under the silent switch, like every other game.
    [session setCategory:AVAudioSessionCategoryPlayback mode:AVAudioSessionModeDefault options:0 error:nil];
    [session setActive:YES error:nil];
}

/// Called by the Rust runtime right before it rebuilds the audio stream on
/// return from the background; the system deactivates the session meanwhile.
void clannad_ios_audio_activate(void) {
    [AVAudioSession.sharedInstance setActive:YES error:nil];
}

/// UIKit has no way to close an app. Backgrounding it is what users read as
/// "quit" and it keeps the saves that were just flushed on disk intact.
void clannad_ios_quit(void) {
    UIApplication *app = UIApplication.sharedApplication;
    SEL suspend = NSSelectorFromString(@"suspend");
    if ([app respondsToSelector:suspend]) {
        [app performSelector:suspend];
        return;
    }
    exit(0);
}

static const NSInteger kCoverTag = 0x434C4E44;  // 'CLND'

/// The app switcher cannot capture a CAMetalLayer, so it would show a black
/// card. A still stands in for the live picture while the scene is inactive.
static void ShowCover(void) {
    UIWindow *window = KeyWindow();
    if (window == nil) return;
    UIImageView *cover = [window viewWithTag:kCoverTag];
    if (cover == nil) {
        UIImage *image = [UIImage imageNamed:@"cover"];
        if (image == nil) return;
        cover = [[UIImageView alloc] initWithImage:image];
        cover.tag = kCoverTag;
        cover.contentMode = UIViewContentModeScaleAspectFill;
        cover.clipsToBounds = YES;
        cover.autoresizingMask =
            UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    }
    cover.frame = window.bounds;
    [window addSubview:cover];
    [window bringSubviewToFront:cover];
}

static void HideCover(void) {
    UIWindow *window = KeyWindow();
    UIImageView *cover = [window viewWithTag:kCoverTag];
    if (cover == nil) return;
    [UIView animateWithDuration:0.18
                     animations:^{
                       cover.alpha = 0;
                     }
                     completion:^(BOOL finished) {
                       [cover removeFromSuperview];
                       cover.alpha = 1;
                     }];
}

static void InstallLifecycleObservers(void) {
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserverForName:UIApplicationWillResignActiveNotification
                        object:nil
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *note) {
                      ShowCover();
                    }];
    [center addObserverForName:UIApplicationDidBecomeActiveNotification
                        object:nil
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *note) {
                      HideCover();
                      clannad_ios_audio_activate();
                    }];
}

@interface ClannadSceneDelegate : UIResponder <UIWindowSceneDelegate, UIDocumentPickerDelegate>
@property (nonatomic, strong) UIWindow *window;
@property (nonatomic, strong) UIViewController *controller;
@property (nonatomic, strong) UILabel *status;
@property (nonatomic, strong) UIButton *pick;
@end

@implementation ClannadSceneDelegate

- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)options {
    if (![scene isKindOfClass:UIWindowScene.class]) return;
    // With a pack installed the Rust runtime creates the window itself.
    if ([NSFileManager.defaultManager fileExistsAtPath:PackPath()]) return;

    UIWindow *window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    UIViewController *controller = [[UIViewController alloc] init];
    controller.view.backgroundColor = UIColor.blackColor;
    window.rootViewController = controller;
    [window makeKeyAndVisible];
    self.window = window;
    self.controller = controller;

    UILabel *title = [[UILabel alloc] init];
    title.text = @"缺少资源包";
    title.font = [UIFont preferredFontForTextStyle:UIFontTextStyleTitle1];
    title.textColor = UIColor.whiteColor;
    title.textAlignment = NSTextAlignmentCenter;

    UILabel *body = [[UILabel alloc] init];
    body.text = @"选择 standard.pak（约 4.4 GB），游戏会把它拷贝到本机，之后就能直接启动。\n\n"
                @"也可以把文件放进「文件」App 里的 CLANNAD 文件夹，或从电脑用 Finder 拖进来。";
    body.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
    body.textColor = UIColor.lightGrayColor;
    body.textAlignment = NSTextAlignmentCenter;
    body.numberOfLines = 0;

    self.status = [[UILabel alloc] init];
    self.status.font = [UIFont preferredFontForTextStyle:UIFontTextStyleFootnote];
    self.status.textColor = UIColor.systemGrayColor;
    self.status.textAlignment = NSTextAlignmentCenter;
    self.status.numberOfLines = 0;

    self.pick = [UIButton buttonWithType:UIButtonTypeSystem];
    [self.pick setTitle:@"选择 standard.pak" forState:UIControlStateNormal];
    self.pick.titleLabel.font = [UIFont preferredFontForTextStyle:UIFontTextStyleHeadline];
    [self.pick addTarget:self action:@selector(presentPicker) forControlEvents:UIControlEventTouchUpInside];

    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:@[title, body, self.pick, self.status]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 24;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [controller.view addSubview:stack];
    UILayoutGuide *safe = controller.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [stack.centerYAnchor constraintEqualToAnchor:safe.centerYAnchor],
        [stack.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor constant:40],
        [stack.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor constant:-40],
    ]];
}

- (void)presentPicker {
    // UTTypeItem picks files of any type: the pack has no registered one, and
    // greying out unknown extensions is the usual reason a picker looks empty.
    // `asCopy:NO` hands over a security-scoped URL instead of duplicating the
    // 4.4 GB into a temporary inbox first.
    UIDocumentPickerViewController *picker =
        [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeItem]
                                                                   asCopy:NO];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    [self.controller presentViewController:picker animated:YES completion:nil];
}

- (void)documentPicker:(UIDocumentPickerViewController *)picker
    didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSURL *url = urls.firstObject;
    if (url == nil) return;
    self.pick.enabled = NO;
    self.status.text = @"正在拷贝…";

    BOOL scoped = [url startAccessingSecurityScopedResource];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSError *error = nil;
        NSString *partial = [PackPath() stringByAppendingString:@".partial"];
        NSFileManager *manager = NSFileManager.defaultManager;
        [manager removeItemAtPath:partial error:nil];
        [manager createFileAtPath:partial contents:nil attributes:nil];

        NSFileHandle *input = [NSFileHandle fileHandleForReadingFromURL:url error:&error];
        NSFileHandle *output = [NSFileHandle fileHandleForWritingToURL:[NSURL fileURLWithPath:partial]
                                                                error:&error];
        unsigned long long total = input.seekToEndOfFile;
        [input seekToFileOffset:0];
        unsigned long long copied = 0;
        NSUInteger step = 8u << 20;
        NSInteger shown = -1;

        while (error == nil) {
            @autoreleasepool {
                NSData *chunk = [input readDataOfLength:step];
                if (chunk.length == 0) break;
                [output writeData:chunk];
                copied += chunk.length;
                NSInteger percent = total > 0 ? (NSInteger)(copied * 100 / total) : -1;
                if (percent != shown) {
                    shown = percent;
                    unsigned long long done = copied >> 20, size = total >> 20;
                    dispatch_async(dispatch_get_main_queue(), ^{
                        self.status.text = [NSString stringWithFormat:@"正在拷贝… %ld%%（%llu / %llu MB）",
                                            (long)percent, done, size];
                    });
                }
            }
        }
        [input closeFile];
        [output closeFile];
        if (error == nil) {
            [manager removeItemAtPath:PackPath() error:nil];
            [manager moveItemAtPath:partial toPath:PackPath() error:&error];
        }
        if (error == nil) PreparePack();
        if (scoped) [url stopAccessingSecurityScopedResource];

        dispatch_async(dispatch_get_main_queue(), ^{
            if (error != nil) {
                self.pick.enabled = YES;
                self.status.text = [NSString stringWithFormat:@"拷贝失败：%@", error.localizedDescription];
                return;
            }
            self.status.text = @"完成。请从后台彻底关闭 CLANNAD，再重新打开。";
            [self.pick setTitle:@"已就绪，重新打开即可游戏" forState:UIControlStateNormal];
        });
    });
}

@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        InstallSceneShim();
        InstallLifecycleObservers();
        ConfigureAudioSession();
        PreparePack();
        if (![NSFileManager.defaultManager fileExistsAtPath:PackPath()]) {
            // No runtime yet: run UIKit just for the scene delegate above.
            return UIApplicationMain(argc, argv, nil, nil);
        }
        // Hands control to the event loop, which calls UIApplicationMain.
        clannad_ios_start();
    }
    return 0;
}
