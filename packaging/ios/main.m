// Minimal UIKit host for the Rust runtime.
//
// winit owns the event loop and calls UIApplicationMain itself, so this file
// only prepares the process: media pack bookkeeping, audio session, safe-area
// plumbing, and the UIScene lifecycle that the iOS 27 SDK requires.
#import <AVFoundation/AVFoundation.h>
#import <UIKit/UIKit.h>
#import <objc/runtime.h>

extern void clannad_ios_start(void);

static NSString *DocumentsDirectory(void) {
    return NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
}

static NSString *PackPath(void) {
    return [DocumentsDirectory() stringByAppendingPathComponent:@"standard.pak"];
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

@interface ClannadSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (nonatomic, strong) UIWindow *window;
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

    NSString *message =
        @"请把 standard.pak 放进「文件」App 的「我的 iPad / CLANNAD」文件夹，然后重新打开游戏。\n\n"
        @"第一次使用：用数据线把 iPad 连到电脑，在 Finder 的「文件」标签页里把 standard.pak"
        @" 拖进 CLANNAD 文件夹。资源包约 4.4 GB，传输需要几分钟。";
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"缺少资源包"
                                                                  message:message
                                                           preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"好" style:UIAlertActionStyleDefault handler:nil]];
    [controller presentViewController:alert animated:YES completion:nil];
}

@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        InstallSceneShim();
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
