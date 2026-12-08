// Minimal UIKit host for the Rust runtime.
//
// winit owns the event loop and calls UIApplicationMain itself, so this file
// only prepares the process: audio session, safe-area plumbing, the UIScene
// lifecycle that the iOS 27 SDK requires, and the decision whether the setup
// wizard or the game comes up first.
#import <AVFoundation/AVFoundation.h>
#import <UIKit/UIKit.h>
#import <objc/runtime.h>
#include <stdlib.h>

#import "setup.h"

extern void clannad_ios_start(void);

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
    // Autoplay can run for minutes without a touch, and iOS dims the screen
    // after the usual idle timeout long before a scene is over. The idle timer
    // stays off for as long as the game owns the foreground, and comes back on
    // as soon as the app is no longer the one being used.
    [center addObserverForName:UIApplicationWillResignActiveNotification
                        object:nil
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *note) {
                      UIApplication.sharedApplication.idleTimerDisabled = NO;
                      ShowCover();
                    }];
    [center addObserverForName:UIApplicationDidBecomeActiveNotification
                        object:nil
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *note) {
                      UIApplication.sharedApplication.idleTimerDisabled = YES;
                      HideCover();
                      clannad_ios_audio_activate();
                    }];
}

/// Set when the pack is unusable, so the scene delegate shows the wizard
/// instead of leaving an empty window for the runtime that never starts.
static BOOL NeedSetup;

@interface ClannadSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation ClannadSceneDelegate

- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)options {
    if (![scene isKindOfClass:UIWindowScene.class]) return;
    // With a usable pack the Rust runtime creates the window itself.
    if (!NeedSetup) return;
    UIWindow *window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    window.rootViewController = [ClannadSetupController setupControllerInRuntime:NO];
    [window makeKeyAndVisible];
    self.window = window;
}

@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        InstallSceneShim();
        InstallLifecycleObservers();
        ConfigureAudioSession();
        [NSFileManager.defaultManager removeItemAtPath:[ClannadPackPath() stringByAppendingString:@".partial"]
                                                error:nil];
        // `UIApplicationMain` can only run once, and winit calls it, so the
        // runtime cannot start and then hand back to a setup screen. Whenever
        // the pack is missing, unverified or not mountable, the wizard takes
        // this launch and the game gets the next one.
        NeedSetup = !ClannadPackVerified() || clannad_ios_pack_check() != NULL;
        if (NeedSetup) {
            // No runtime yet: run UIKit just for the wizard above.
            return UIApplicationMain(argc, argv, nil, nil);
        }
        // Hands control to the event loop, which calls UIApplicationMain.
        clannad_ios_start();
    }
    return 0;
}
