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
#include <sys/stat.h>
#include <errno.h>
#include <stdio.h>
#import <CommonCrypto/CommonDigest.h>
extern const char *clannad_ios_pack_sha256(void);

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
    NSString *text = @"从同一次 iPad 构建下载并解压 standard.pak。打开 CLANNAD 选择它，或用 Finder 放进这个文件夹。\n"
        @"再把自己的《CLANNAD》原版游戏目录复制到 iPad，首次进入标题画面时选择该目录。存档位于 saves 文件夹。\n";
    if (![text isEqualToString:[NSString stringWithContentsOfFile:readme encoding:NSUTF8StringEncoding error:nil]])
        [text writeToFile:readme atomically:YES encoding:NSUTF8StringEncoding error:nil];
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

static NSString *PackStamp(void) {
    struct stat info;
    if (stat(PackPath().fileSystemRepresentation, &info) != 0 || !S_ISREG(info.st_mode)) return nil;
    return [NSString stringWithFormat:@"%s/%llu/%llu/%lld/%lld/%ld/%lld/%ld",
        clannad_ios_pack_sha256(), (unsigned long long)info.st_dev, (unsigned long long)info.st_ino,
        (long long)info.st_size, (long long)info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec,
        (long long)info.st_ctimespec.tv_sec, info.st_ctimespec.tv_nsec];
}

static BOOL PackReady(void) {
    return [PackStamp() isEqualToString:[NSUserDefaults.standardUserDefaults stringForKey:@"verifiedPack"]];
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
    if (PackReady()) return;

    UIWindow *window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    UIViewController *controller = [[UIViewController alloc] init];
    controller.view.backgroundColor = UIColor.blackColor;
    window.rootViewController = controller;
    [window makeKeyAndVisible];
    self.window = window;
    self.controller = controller;

    UILabel *title = [[UILabel alloc] init];
    title.text = @"准备重制版资源包";
    title.font = [UIFont preferredFontForTextStyle:UIFontTextStyleTitle1];
    title.textColor = UIColor.whiteColor;
    title.textAlignment = NSTextAlignmentCenter;

    UILabel *body = [[UILabel alloc] init];
    body.text = @"选择与本次安装包配套的 standard.pak。也可以先用 Finder 将它放进 CLANNAD 文件夹。";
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
    if ([NSFileManager.defaultManager fileExistsAtPath:PackPath()]) {
        [self importURL:[NSURL fileURLWithPath:PackPath()] inPlace:YES];
    }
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
    [self importURL:url inPlace:[url.URLByStandardizingPath.path isEqualToString:PackPath()]];
}

- (void)importURL:(NSURL *)url inPlace:(BOOL)installed {
    self.pick.enabled = NO;
    self.status.text = installed ? @"正在核验已放入的资源包…" : @"正在导入并核验资源包…";
    BOOL scoped = [url startAccessingSecurityScopedResource];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSFileManager *manager = NSFileManager.defaultManager;
        NSString *partial = [PackPath() stringByAppendingString:@".partial"];
        NSString *before = installed ? PackStamp() : nil;
        NSError *error = nil;
        NSFileHandle *output = nil;
        if (!installed) {
            [manager removeItemAtPath:partial error:nil];
            if (![manager createFileAtPath:partial contents:nil attributes:nil])
                error = [NSError errorWithDomain:NSPOSIXErrorDomain code:EIO userInfo:nil];
            if (!error) output = [NSFileHandle fileHandleForWritingToURL:[NSURL fileURLWithPath:partial] error:&error];
        }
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
                if ((copied >> 20) % 64 == 0) {
                    NSString *progress = [NSString stringWithFormat:@"正在核验… %llu MB", copied >> 20];
                    dispatch_async(dispatch_get_main_queue(), ^{ self.status.text = progress; });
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
        unsigned char bytes[CC_SHA256_DIGEST_LENGTH];
        CC_SHA256_Final(bytes, &hash);
        NSMutableString *hex = [NSMutableString string];
        for (NSUInteger i = 0; i < sizeof(bytes); i++) [hex appendFormat:@"%02x", bytes[i]];
        if (!error && (![hex isEqualToString:[NSString stringWithUTF8String:clannad_ios_pack_sha256()]] ||
                       (installed && ![before isEqualToString:PackStamp()]))) {
            error = [NSError errorWithDomain:@"CLANNAD" code:1 userInfo:@{NSLocalizedDescriptionKey:
                @"文件不完整或与此安装包不匹配，请选择同一次构建的 standard.pak。"}];
        }
        if (!installed && !error && rename(partial.fileSystemRepresentation, PackPath().fileSystemRepresentation))
            error = [NSError errorWithDomain:NSPOSIXErrorDomain code:errno userInfo:nil];
        if (!installed && error) [manager removeItemAtPath:partial error:nil];
        if (!error) {
            PreparePack();
            [NSUserDefaults.standardUserDefaults setObject:PackStamp() forKey:@"verifiedPack"];
        }
        if (scoped) [url stopAccessingSecurityScopedResource];
        dispatch_async(dispatch_get_main_queue(), ^{
            self.pick.enabled = error != nil;
            self.status.text = error ? error.localizedDescription : @"资源包已就绪。请从后台关闭 CLANNAD，再重新打开。";
        });
    });
}

@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        InstallSceneShim();
        InstallLifecycleObservers();
        ConfigureAudioSession();
        [NSFileManager.defaultManager removeItemAtPath:[PackPath() stringByAppendingString:@".partial"] error:nil];
        if (!PackReady()) {
            // No runtime yet: run UIKit just for the scene delegate above.
            return UIApplicationMain(argc, argv, nil, nil);
        }
        // Hands control to the event loop, which calls UIApplicationMain.
        clannad_ios_start();
    }
    return 0;
}
