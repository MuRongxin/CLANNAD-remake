#include <stdbool.h>
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

extern void clannad_ios_check_directory(const char *);
static NSString *const Bookmark = @"CLANNADOriginalDirectory";

@interface OriginalDirectory : UIViewController <UIDocumentPickerDelegate>
@property(nonatomic,strong) NSURL *url;
@property(nonatomic) BOOL scoped;
@property(nonatomic,strong) UIButton *pick;
@property(nonatomic,strong) UILabel *status;
- (void)check:(NSURL *)url;
- (void)releaseDirectory;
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
    self.status.text = @"把电脑上的整个《CLANNAD》原版游戏文件夹复制到 iPad，再选择它。";
    self.status.numberOfLines = 0;
    self.status.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
    self.pick = [UIButton buttonWithType:UIButtonTypeSystem];
    [self.pick setTitle:@"选择文件夹" forState:UIControlStateNormal];
    [self.pick addTarget:self action:@selector(choose) forControlEvents:UIControlEventTouchUpInside];
    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:@[title, self.status, self.pick]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 18;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:stack];
    UILayoutGuide *guide = self.view.layoutMarginsGuide;
    [NSLayoutConstraint activateConstraints:@[
        [stack.leadingAnchor constraintEqualToAnchor:guide.leadingAnchor constant:8],
        [stack.trailingAnchor constraintEqualToAnchor:guide.trailingAnchor constant:-8],
        [stack.centerYAnchor constraintEqualToAnchor:self.view.safeAreaLayoutGuide.centerYAnchor],
        [self.pick.heightAnchor constraintGreaterThanOrEqualToConstant:44],
    ]];
}
- (void)choose {
    UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc]
        initForOpeningContentTypes:@[UTTypeFolder] asCopy:NO];
    picker.delegate = self;
    [self presentViewController:picker animated:YES completion:nil];
}
- (void)releaseDirectory {
    if (self.scoped) [self.url stopAccessingSecurityScopedResource];
    self.scoped = NO;
    self.url = nil;
}
- (void)check:(NSURL *)url {
    [self releaseDirectory];
    self.url = url;
    self.scoped = [url startAccessingSecurityScopedResource];
    self.pick.enabled = NO;
    self.status.text = @"正在读取所选文件夹…";
    clannad_ios_check_directory(url.fileSystemRepresentation);
}
- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    if (urls.firstObject) [self check:urls.firstObject];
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
    directory.preferredContentSize = CGSizeMake(480, 240);
    [host presentViewController:directory animated:YES completion:^{
        NSData *data = [NSUserDefaults.standardUserDefaults dataForKey:Bookmark];
        BOOL stale = NO;
        NSURL *url = data ? [NSURL URLByResolvingBookmarkData:data options:0 relativeToURL:nil
                             bookmarkDataIsStale:&stale error:nil] : nil;
        if (url) [directory check:url];
    }];
    return true;
}

void clannad_ios_resource_status(int state, const char *text) {
    NSString *message = [NSString stringWithUTF8String:text];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (state <= 0) directory.status.text = message;
        if (state == 0) return;
        if (state < 0) {
            [directory releaseDirectory];
            [NSUserDefaults.standardUserDefaults removeObjectForKey:Bookmark];
            directory.pick.enabled = YES;
            return;
        }
        NSData *bookmark = [directory.url bookmarkDataWithOptions:NSURLBookmarkCreationMinimalBookmark
                           includingResourceValuesForKeys:nil relativeToURL:nil error:nil];
        if (bookmark) [NSUserDefaults.standardUserDefaults setObject:bookmark forKey:Bookmark];
        [directory dismissViewControllerAnimated:YES completion:nil];
    });
}
