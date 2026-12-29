#import <WebKit/WebKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

bool cody_reduce_transparency(void) {
    return NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceTransparency;
}

// Invoked on the main thread with a borrowed WKWebView. Ownership of context
// passes to exactly one completion, even if the window closes mid-snapshot.
typedef void (*WindowReply)(void *context, const char *json);

typedef void (^WindowResult)(NSDictionary *result);

static void finishPreview(NSBitmapImageRep *bitmap, NSMutableDictionary *meta, WindowResult finish) {
    NSData *jpeg = [bitmap representationUsingType:NSBitmapImageFileTypeJPEG
                                        properties:@{NSImageCompressionFactor: @0.72}];
    if (!jpeg.length || jpeg.length > 1500000) {
        finish(@{@"error": @"Could not fit the window in a 1.5 MB preview."});
        return;
    }
    meta[@"image"] = [jpeg base64EncodedStringWithOptions:0];
    finish(meta);
}

static NSString *const recordingDenied =
    @"macOS denied Screen Recording. Enable Codypendent in Privacy & Security → Screen & System Audio Recording, then quit and reopen it.";

API_AVAILABLE(macos(14.0))
static void captureFailure(NSError *error, WindowResult finish) {
    BOOL denied = [error.domain isEqualToString:SCStreamErrorDomain] && error.code == SCStreamErrorUserDeclined;
    finish(@{@"error": denied ? recordingDenied : @"Could not capture this window. Keep it visible and try again."});
}

// Bind the request to the window selected at countdown expiry, even if a
// system prompt changes the foreground app. Never substitute another window.
API_AVAILABLE(macos(14.0))
static void captureWindow(pid_t pid, CGWindowID number, NSMutableDictionary *meta, WindowResult finish) {
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, NSError *error) {
        if (!content || error) {
            captureFailure(error, finish);
            return;
        }
        for (SCWindow *target in content.windows) {
            if (target.windowID != number || target.owningApplication.processID != pid) continue;
            meta[@"title"] = target.title ?: meta[@"title"];
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:target];
            SCStreamConfiguration *config = [SCStreamConfiguration new];
            CGSize size = target.frame.size;
            CGFloat scale = MIN(MAX(1.0, filter.pointPixelScale), 1600.0 / MAX(1.0, MAX(size.width, size.height)));
            config.width = MAX(1, floor(size.width * scale));
            config.height = MAX(1, floor(size.height * scale));
            config.showsCursor = NO;
            config.ignoreShadowsSingleWindow = YES;
            [SCScreenshotManager captureImageWithFilter:filter configuration:config
                completionHandler:^(CGImageRef image, NSError *captureError) {
                if (!image || captureError) {
                    captureFailure(captureError, finish);
                    return;
                }
                finishPreview([[NSBitmapImageRep alloc] initWithCGImage:image], meta, finish);
            }];
            return;
        }
        finish(@{@"error": @"The selected window is no longer available for sharing."});
    }];
}

void cody_window_target(void *host, bool thisWindow, void *context, WindowReply reply) {
    WKWebView *view = (__bridge WKWebView *)host;
    NSRunningApplication *app = thisWindow ? NSRunningApplication.currentApplication : NSWorkspace.sharedWorkspace.frontmostApplication;
    WindowResult finish = ^(NSDictionary *result) {
        NSData *data = [NSJSONSerialization dataWithJSONObject:result options:0 error:nil];
        NSString *text = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
        reply(context, text.UTF8String ?: "{}");
    };
    if (!app) {
        finish(@{@"error": @"No foreground application. Switch to the target window and retry."});
        return;
    }
    pid_t pid = app.processIdentifier;
    BOOL own = pid == NSProcessInfo.processInfo.processIdentifier;
    NSInteger number = 0;
    NSString *title = @"";
    if (own) {
        NSWindow *window = thisWindow ? view.window : (NSApp.keyWindow ?: NSApp.mainWindow);
        if (!window || !window.visible || window.miniaturized) {
            finish(@{@"error": @"Bring a Codypendent window to the front and retry."});
            return;
        }
        number = window.windowNumber;
        title = window.title ?: @"";
    } else {
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        for (NSDictionary *w in windows) {
            CGRect bounds;
            if ([w[(id)kCGWindowOwnerPID] intValue] != pid || [w[(id)kCGWindowLayer] intValue] != 0 ||
                !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)w[(id)kCGWindowBounds], &bounds) ||
                bounds.size.width <= 100 || bounds.size.height <= 70) continue;
            number = [w[(id)kCGWindowNumber] integerValue];
            title = w[(id)kCGWindowName] ?: @"";
            break;
        }
    }
    if (number <= 0) {
        finish(@{@"error": @"No visible window for the foreground app. Bring its window to the front and retry."});
        return;
    }
    NSMutableDictionary *meta = [@{@"pid": @(pid), @"id": @(number), @"app": app.localizedName ?: @"",
                                  @"title": title, @"controls": @[]} mutableCopy];
    if (thisWindow && (!own || view.window.windowNumber != number)) {
        finish(@{@"error": @"The original Codypendent window closed."});
        return;
    }
    if (!own || view.window.windowNumber != number) {
        if (@available(macOS 14.0, *)) {
            captureWindow(pid, (CGWindowID)number, meta, finish);
            return;
        }
        if (!own && !CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess()) {
            finish(@{@"error": recordingDenied});
            return;
        }
        finish(meta);
        return;
    }
    // The current app can render its own page without screen recording access.
    WKSnapshotConfiguration *config = [WKSnapshotConfiguration new];
    NSRect bounds = view.bounds;
    CGFloat scale = MIN(1.0, 1600.0 / (MAX(bounds.size.width, bounds.size.height) *
                                     MAX(1.0, view.window.backingScaleFactor)));
    config.snapshotWidth = @(MAX(1.0, floor(bounds.size.width * scale)));
    [view takeSnapshotWithConfiguration:config completionHandler:^(NSImage *image, NSError *error) {
        if (!image || error || view.window.windowNumber != number) {
            finish(@{@"error": @"Could not render the Codypendent window. Keep it open and retry."});
            return;
        }
        NSBitmapImageRep *bitmap = [NSBitmapImageRep imageRepWithData:image.TIFFRepresentation];
        finishPreview(bitmap, meta, finish);
    }];
}
