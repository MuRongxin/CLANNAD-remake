#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

extern void clannad_ios_check_directory(const char *);
static NSString *const Bookmark = @"CLANNADOriginalDirectory";
static UIViewController *Host(void) {
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *window in ((UIWindowScene *)scene).windows)
            if (window.isKeyWindow) return window.rootViewController;
    }
    return nil;
}

@interface OriginalDirectory : NSObject <UIDocumentPickerDelegate>
@property(nonatomic,strong) NSURL *url;
@property(nonatomic) BOOL scoped;
@property(nonatomic,strong) UIAlertController *progress;
- (void)choose:(NSString *)message;
- (void)check:(NSURL *)url;
@end

@implementation OriginalDirectory
- (void)choose:(NSString *)message {
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"请选择原版游戏安装目录"
        message:message preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"选择文件夹" style:UIAlertActionStyleDefault
        handler:^(UIAlertAction *action) {
            UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc]
                initForOpeningContentTypes:@[UTTypeFolder] asCopy:NO];
            picker.delegate = self;
            [Host() presentViewController:picker animated:YES completion:nil];
        }]];
    [Host() presentViewController:alert animated:YES completion:nil];
}
- (void)check:(NSURL *)url {
    self.url = url;
    self.scoped = [url startAccessingSecurityScopedResource];
    self.progress = [UIAlertController alertControllerWithTitle:@"正在检查原版资源"
        message:@"正在读取所选文件夹…" preferredStyle:UIAlertControllerStyleAlert];
    [Host() presentViewController:self.progress animated:YES completion:^{
        clannad_ios_check_directory(url.fileSystemRepresentation);
    }];
}
- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSURL *url = urls.firstObject;
    [picker dismissViewControllerAnimated:YES completion:^{
        if (url) [self check:url]; else [self choose:@"请选择已复制到 iPad 的原版游戏文件夹。"];
    }];
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)picker {
    [picker dismissViewControllerAnimated:YES completion:^{ [self choose:@"请选择已复制到 iPad 的原版游戏文件夹。"]; }];
}
@end

static OriginalDirectory *directory;
void clannad_ios_resource_prompt(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        directory = [OriginalDirectory new];
        NSData *data = [NSUserDefaults.standardUserDefaults dataForKey:Bookmark];
        BOOL stale = NO;
        NSURL *url = data ? [NSURL URLByResolvingBookmarkData:data options:0 relativeToURL:nil
                             bookmarkDataIsStale:&stale error:nil] : nil;
        if (url) [directory check:url];
        else [directory choose:@"先把电脑上的整个《CLANNAD》原版游戏文件夹复制到 iPad，再选择它。"];
    });
}

void clannad_ios_resource_status(int state, const char *text) {
    NSString *message = [NSString stringWithUTF8String:text];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (state == 0) { directory.progress.message = message; return; }
        if (state > 0) {
            NSData *bookmark = [directory.url bookmarkDataWithOptions:NSURLBookmarkCreationMinimalBookmark
                               includingResourceValuesForKeys:nil relativeToURL:nil error:nil];
            if (bookmark) [NSUserDefaults.standardUserDefaults setObject:bookmark forKey:Bookmark];
        } else {
            if (directory.scoped) [directory.url stopAccessingSecurityScopedResource];
            directory.url = nil;
            [NSUserDefaults.standardUserDefaults removeObjectForKey:Bookmark];
        }
        [directory.progress dismissViewControllerAnimated:YES completion:^{
            directory.progress = nil;
            if (state < 0) [directory choose:message];
        }];
    });
}
