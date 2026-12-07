// The two files a sideloaded build cannot ship with, and the one screen that
// asks for both of them.
#import <Foundation/Foundation.h>
#import <UIKit/UIKit.h>

/// The app's Documents folder, visible in the Files app as "我的 iPad / CLANNAD".
/// Creates it, and the instructions file inside, on first use.
NSString *ClannadDocuments(void);
NSString *ClannadPackPath(void);
bool ClannadPackVerified(void);

/// Null when the runtime would mount the pack in Documents; otherwise the
/// reason, as a nul-terminated UTF-8 string that lives for the process.
extern const char *clannad_ios_pack_check(void);

/// Checks the installation found in Documents without showing anything. Called
/// once by the runtime after its first frame; the sheet only opens on failure.
bool clannad_ios_resource_check(void);

@interface ClannadSetupController : UIViewController
/// `runtime` is YES once the Rust event loop exists: the pack is already
/// mounted, and the original folder can be checked for real.
+ (instancetype)setupControllerInRuntime:(BOOL)runtime;
- (void)applyStatus:(NSString *)text state:(NSInteger)state;
- (void)releaseFolder;
@end
