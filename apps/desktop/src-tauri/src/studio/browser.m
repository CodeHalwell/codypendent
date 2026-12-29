#import <WebKit/WebKit.h>
#import <objc/runtime.h>

static char previewKey;

static BOOL canVisit(NSURL *url) {
    if (!url.host.length || url.user || url.password || url.absoluteString.length > 4096) return NO;
    if (url.port && (url.port.integerValue < 1 || url.port.integerValue > 65535)) return NO;
    if ([url.scheme.lowercaseString isEqual:@"https"]) return YES;
    BOOL local = [@[@"localhost", @"127.0.0.1"] containsObject:url.host.lowercaseString];
    return local && [url.scheme.lowercaseString isEqual:@"http"];
}

@interface CodyPage : NSObject <WKNavigationDelegate>
@property (strong) WKWebView *view;
@property (copy) NSString *owner;
@property (copy) NSString *failure;
@property (strong) NSURL *requested;
@end

@implementation CodyPage
- (instancetype)initWithHost:(WKWebView *)host owner:(NSString *)owner {
    self = [super init];
    if (self) {
        _owner = owner;
        WKWebViewConfiguration *config = [WKWebViewConfiguration new];
        config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
        _view = [[WKWebView alloc] initWithFrame:NSZeroRect configuration:config];
        _view.hidden = YES;
        _view.navigationDelegate = self;
        _view.allowsBackForwardNavigationGestures = YES;
        [host.superview addSubview:_view positioned:NSWindowAbove relativeTo:host];
    }
    return self;
}

- (void)open:(NSURL *)url {
    if (!canVisit(url)) {
        self.failure = @"Enter an HTTPS address or a local server.";
        return;
    }
    self.failure = nil;
    self.requested = url;
    [self.view loadRequest:[NSURLRequest requestWithURL:url]];
}

- (void)webView:(WKWebView *)webView decidePolicyForNavigationAction:(WKNavigationAction *)action
        decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
    if (action.targetFrame && !action.targetFrame.mainFrame) {
        decide(WKNavigationActionPolicyAllow);
        return;
    }
    NSURL *url = action.request.URL;
    if (!canVisit(url)) {
        decide(WKNavigationActionPolicyCancel);
        self.failure = @"This address cannot open in Codypendent. Use HTTPS or localhost.";
        return;
    }
    if (!action.targetFrame) {
        decide(WKNavigationActionPolicyCancel);
        if (action.navigationType == WKNavigationTypeLinkActivated) [self open:url];
        return;
    }
    self.failure = nil;
    self.requested = url;
    decide(WKNavigationActionPolicyAllow);
}

- (void)webView:(WKWebView *)webView decidePolicyForNavigationResponse:(WKNavigationResponse *)response
        decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    BOOL allow = !response.isForMainFrame || (response.canShowMIMEType && canVisit(response.response.URL));
    if (!allow) self.failure = @"This content cannot be displayed in the browser.";
    decide(allow ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
}

- (void)webView:(WKWebView *)webView didFailProvisionalNavigation:(WKNavigation *)navigation
        withError:(NSError *)error {
    if (error.code != NSURLErrorCancelled && !self.failure) self.failure = error.localizedDescription;
}

- (void)webView:(WKWebView *)webView didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self webView:webView didFailProvisionalNavigation:navigation withError:error];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)webView {
    self.failure = @"The page stopped responding. Reload to try again.";
}

- (void)place:(NSDictionary *)bounds inHost:(NSView *)host {
    if (![bounds isKindOfClass:NSDictionary.class] || self.failure || [bounds[@"viewport"] doubleValue] <= 0) {
        self.view.hidden = YES;
        return;
    }
    NSRect content = host.window.contentLayoutRect;
    CGFloat scale = NSWidth(content) / [bounds[@"viewport"] doubleValue];
    CGFloat top = NSMaxY(content) - [bounds[@"y"] doubleValue] * scale;
    CGFloat height = [bounds[@"height"] doubleValue] * scale;
    NSRect box = NSMakeRect(NSMinX(content) + [bounds[@"x"] doubleValue] * scale,
        top - height, [bounds[@"width"] doubleValue] * scale, height);
    NSRect rect = [host.superview convertRect:NSIntersectionRect(content, box) fromView:nil];
    self.view.hidden = NSIsEmptyRect(rect);
    if (!NSEqualRects(self.view.frame, rect)) self.view.frame = rect;
}

- (NSDictionary *)apply:(NSDictionary *)request inHost:(NSView *)host {
    NSString *action = request[@"action"];
    if ([action isEqual:@"open"] && [request[@"url"] isKindOfClass:NSString.class]) {
        [self open:[NSURL URLWithString:request[@"url"]]];
    } else if ([action isEqual:@"back"]) {
        self.failure = nil;
        [self.view goBack];
    } else if ([action isEqual:@"forward"]) {
        self.failure = nil;
        [self.view goForward];
    } else if ([action isEqual:@"reload"]) {
        if (self.failure) [self open:self.requested];
        else [self.view reload];
    }
    [self place:request[@"bounds"] inHost:host];
    NSURL *address = (self.failure || self.view.loading) ? self.requested : self.view.URL;
    return @{@"url": address.absoluteString ?: self.requested.absoluteString ?: @"",
             @"loading": @(self.view.loading), @"error": self.failure ?: @"",
             @"back": @(self.view.canGoBack), @"forward": @(self.view.canGoForward)};
}
@end

void cody_preview_reset(void *raw) {
    WKWebView *host = (__bridge WKWebView *)raw;
    CodyPage *page = objc_getAssociatedObject(host, &previewKey);
    [page.view stopLoading];
    [page.view removeFromSuperview];
    objc_setAssociatedObject(host, &previewKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

char *cody_preview(void *raw, const char *bytes) {
    WKWebView *host = (__bridge WKWebView *)raw;
    NSData *data = [NSData dataWithBytes:bytes length:strlen(bytes)];
    NSDictionary *request = [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
    CodyPage *page = objc_getAssociatedObject(host, &previewKey);
    if (![page.owner isEqual:request[@"owner"]]) {
        if (![request[@"action"] isEqual:@"open"]) return strdup("null");
        cody_preview_reset(raw);
        page = [[CodyPage alloc] initWithHost:host owner:request[@"owner"]];
        objc_setAssociatedObject(host, &previewKey, page, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    if ([request[@"action"] isEqual:@"close"]) {
        cody_preview_reset(raw);
        return strdup("null");
    }
    NSDictionary *result = [page apply:request inHost:host];
    NSData *json = [NSJSONSerialization dataWithJSONObject:result options:0 error:NULL];
    return json ? strndup(json.bytes, json.length) : NULL;
}

void cody_preview_free(char *reply) { free(reply); }
