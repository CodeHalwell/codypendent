#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>

// Render only the page's graphics. No viewer, annotations, links or JavaScript.
static CGImageRef rasterPage(CGPDFPageRef page) {
    CGRect box = CGPDFPageGetBoxRect(page, kCGPDFCropBox);
    CGFloat width = box.size.width, height = box.size.height;
    if (!isfinite(width) || !isfinite(height) || width < 1 || height < 1) return NULL;
    CGFloat scale = MIN(3, 2000 / MAX(width, height));
    size_t w = MAX(1, round(width * scale));
    size_t h = MAX(1, round(height * scale));
    if (CGPDFPageGetRotationAngle(page) % 180 != 0) {
        size_t temp = w;
        w = h;
        h = temp;
    }
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    if (!space) return NULL;
    CGContextRef ctx = CGBitmapContextCreate(NULL, w, h, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (!ctx) return NULL;
    CGRect view = CGRectMake(0, 0, w, h);
    CGContextSetRGBFillColor(ctx, 1, 1, 1, 1);
    CGContextFillRect(ctx, view);
    CGContextConcatCTM(ctx, CGPDFPageGetDrawingTransform(page, kCGPDFCropBox, view, 0, true));
    CGContextDrawPDFPage(ctx, page);
    CGImageRef image = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    return image;
}

char *cody_pdf_preview(const uint8_t *bytes, size_t length, uint32_t page, uint32_t *pages) {
    @autoreleasepool {
        CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, bytes, length, NULL);
        if (!provider) return NULL;
        CGPDFDocumentRef doc = CGPDFDocumentCreateWithProvider(provider);
        CGDataProviderRelease(provider);
        if (!doc) return NULL;
        *pages = (uint32_t)CGPDFDocumentGetNumberOfPages(doc);
        CGPDFPageRef selected = page && page <= *pages ? CGPDFDocumentGetPage(doc, page) : NULL;
        CGImageRef image = selected ? rasterPage(selected) : NULL;
        CGPDFDocumentRelease(doc);
        if (!image) return NULL;
        NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
        CGImageRelease(image);
        NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (png.length == 0 || png.length > 16 * 1024 * 1024) return NULL;
        return strdup([png base64EncodedStringWithOptions:0].UTF8String);
    }
}

void cody_pdf_release(char *encoded) { free(encoded); }
