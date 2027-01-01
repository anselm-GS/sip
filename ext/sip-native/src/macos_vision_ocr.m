/**
 * [INPUT]: macOS PDFKit (PDFDocument, PDFPage), CoreGraphics, ImageIO, Vision (VNRecognizeTextRequest), and Foundation.
 * [OUTPUT]: C ABI sip_macos_ocr_pdf_page(pdf_path_utf8, page_index_zero_based, max_dim) with lock-guarded 1-entry PDFDocument
 *           reuse cache (keyed by path/mtime/size) returning heap-allocated JSON string with normalized Vision line bounding
 *           boxes (origin bottom-left matching PDF mediaBox), freed via sip_free_cstr; and sip_macos_render_pdf_cover.
 * [POS]: 100% offline Apple Vision OCR and PDFKit cover renderer backend for PDFs, invoked from book_ocr.rs and book_extract.rs.
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <PDFKit/PDFKit.h>
#import <Vision/Vision.h>
#include <stdlib.h>
#include <string.h>

static char *sip_dup_json_obj(NSDictionary *obj) {
    NSError *err = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:obj options:0 error:&err];
    if (!data || err) {
        return strdup("{\"supported\":true,\"text\":\"\",\"lines\":[]}");
    }
    NSString *s = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return s ? strdup([s UTF8String]) : strdup("{\"supported\":true,\"text\":\"\",\"lines\":[]}");
}

static CGImageRef sip_render_pdf_page(PDFPage *page, CGFloat maxDim) {
    NSRect bounds = [page boundsForBox:kPDFDisplayBoxMediaBox];
    if (bounds.size.width <= 0 || bounds.size.height <= 0) return NULL;
    CGFloat maxSide = MAX(bounds.size.width, bounds.size.height);
    CGFloat scale = MIN(maxDim / maxSide, 2.5);
    size_t width = (size_t)MAX(1, llround(bounds.size.width * scale));
    size_t height = (size_t)MAX(1, llround(bounds.size.height * scale));
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    if (!cs) return NULL;
    CGContextRef ctx = CGBitmapContextCreate(
        NULL, width, height, 8, 0, cs, kCGImageAlphaPremultipliedLast
    );
    CGColorSpaceRelease(cs);
    if (!ctx) return NULL;
    CGContextSetRGBFillColor(ctx, 1.0, 1.0, 1.0, 1.0);
    CGContextFillRect(ctx, CGRectMake(0, 0, width, height));
    CGContextScaleCTM(ctx, scale, scale);
    CGContextTranslateCTM(ctx, -bounds.origin.x, -bounds.origin.y);
    [page drawWithBox:kPDFDisplayBoxMediaBox toContext:ctx];
    CGImageRef image = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    return image;
}

int sip_macos_render_pdf_cover(const char *pdf_path_utf8, const char *out_jpg_path_utf8, int max_dim) {
    @autoreleasepool {
        if (!pdf_path_utf8 || !out_jpg_path_utf8) return 0;
        NSString *pdfPath = [NSString stringWithUTF8String:pdf_path_utf8];
        NSString *outPath = [NSString stringWithUTF8String:out_jpg_path_utf8];
        if (!pdfPath.length || !outPath.length) return 0;
        PDFDocument *doc = [[PDFDocument alloc] initWithURL:[NSURL fileURLWithPath:pdfPath]];
        if (!doc || [doc pageCount] == 0) return 0;
        PDFPage *page = [doc pageAtIndex:0];
        if (!page) return 0;
        CGFloat dim = (max_dim >= 240 && max_dim <= 1200) ? (CGFloat)max_dim : 480.0;
        CGImageRef cgImg = sip_render_pdf_page(page, dim);
        if (!cgImg) return 0;
        NSURL *outUrl = [NSURL fileURLWithPath:outPath];
        CGImageDestinationRef dest = CGImageDestinationCreateWithURL(
            (__bridge CFURLRef)outUrl,
            CFSTR("public.jpeg"),
            1,
            NULL
        );
        if (!dest) {
            CGImageRelease(cgImg);
            return 0;
        }
        NSDictionary *props = @{
            (__bridge NSString *)kCGImageDestinationLossyCompressionQuality: @(0.82),
        };
        CGImageDestinationAddImage(dest, cgImg, (__bridge CFDictionaryRef)props);
        bool ok = CGImageDestinationFinalize(dest);
        CFRelease(dest);
        CGImageRelease(cgImg);
        return ok ? 1 : 0;
    }
}

static NSLock *gPdfCacheLock = nil;
static NSString *gCachedPdfPath = nil;
static NSTimeInterval gCachedPdfMtime = 0;
static unsigned long long gCachedPdfSize = 0;
static PDFDocument *gCachedPdfDoc = nil;

static void sip_ensure_pdf_cache_lock(void) {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        gPdfCacheLock = [[NSLock alloc] init];
    });
}

static CGImageRef sip_render_cached_pdf_page(NSString *path, int page_index_zero_based, CGFloat maxDim) {
    sip_ensure_pdf_cache_lock();
    NSDictionary *attrs = [[NSFileManager defaultManager] attributesOfItemAtPath:path error:nil];
    if (!attrs) {
        [gPdfCacheLock lock];
        if (gCachedPdfPath && [gCachedPdfPath isEqualToString:path]) {
            gCachedPdfPath = nil;
            gCachedPdfMtime = 0;
            gCachedPdfSize = 0;
            gCachedPdfDoc = nil;
        }
        [gPdfCacheLock unlock];
        return NULL;
    }
    NSDate *modDate = attrs[NSFileModificationDate];
    NSTimeInterval mtime = modDate ? [modDate timeIntervalSince1970] : 0;
    unsigned long long fileSize = [attrs fileSize];

    [gPdfCacheLock lock];
    PDFDocument *doc = nil;
    if (gCachedPdfDoc && gCachedPdfPath &&
        [gCachedPdfPath isEqualToString:path] &&
        gCachedPdfMtime == mtime &&
        gCachedPdfSize == fileSize) {
        doc = gCachedPdfDoc;
    } else {
        NSURL *url = [NSURL fileURLWithPath:path];
        doc = [[PDFDocument alloc] initWithURL:url];
        if (doc) {
            gCachedPdfPath = [path copy];
            gCachedPdfMtime = mtime;
            gCachedPdfSize = fileSize;
            gCachedPdfDoc = doc;
        }
    }
    CGImageRef cgImg = NULL;
    if (doc && (NSUInteger)page_index_zero_based < [doc pageCount]) {
        PDFPage *page = [doc pageAtIndex:(NSUInteger)page_index_zero_based];
        if (page) {
            cgImg = sip_render_pdf_page(page, maxDim);
        }
    }
    [gPdfCacheLock unlock];
    return cgImg;
}

char *sip_macos_ocr_pdf_page(const char *pdf_path_utf8, int page_index_zero_based, int max_dim) {
    @autoreleasepool {
        if (!pdf_path_utf8 || page_index_zero_based < 0) {
            return sip_dup_json_obj(@{
                @"supported": @YES,
                @"text": @"",
                @"lines": @[]
            });
        }
        NSString *path = [NSString stringWithUTF8String:pdf_path_utf8];
        if (!path.length) {
            return sip_dup_json_obj(@{@"supported": @YES, @"text": @"", @"lines": @[]});
        }
        CGFloat dim = (max_dim >= 600 && max_dim <= 3200) ? (CGFloat)max_dim : 1800.0;
        CGImageRef cgImg = sip_render_cached_pdf_page(path, page_index_zero_based, dim);
        if (!cgImg) {
            return sip_dup_json_obj(@{@"supported": @YES, @"text": @"", @"lines": @[]});
        }

        VNRecognizeTextRequest *req = [[VNRecognizeTextRequest alloc] init];
        req.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        req.usesLanguageCorrection = YES;
        req.recognitionLanguages = @[@"zh-Hans", @"zh-Hant", @"en-US"];

        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:cgImg options:@{}];
        NSError *err = nil;
        BOOL ok = [handler performRequests:@[req] error:&err];
        CGImageRelease(cgImg);
        if (!ok || req.results.count == 0) {
            return sip_dup_json_obj(@{@"supported": @YES, @"text": @"", @"lines": @[]});
        }

        NSArray<VNRecognizedTextObservation *> *sorted = [req.results sortedArrayUsingComparator:^NSComparisonResult(VNRecognizedTextObservation *a, VNRecognizedTextObservation *b) {
            CGFloat ay = CGRectGetMidY(a.boundingBox);
            CGFloat by = CGRectGetMidY(b.boundingBox);
            if (fabs(ay - by) > 0.018) {
                return ay > by ? NSOrderedAscending : NSOrderedDescending;
            }
            return a.boundingBox.origin.x < b.boundingBox.origin.x ? NSOrderedAscending : NSOrderedDescending;
        }];

        NSMutableArray<NSDictionary *> *lines = [NSMutableArray arrayWithCapacity:sorted.count];
        NSMutableArray<NSString *> *texts = [NSMutableArray arrayWithCapacity:sorted.count];
        for (VNRecognizedTextObservation *obs in sorted) {
            VNRecognizedText *top = [[obs topCandidates:1] firstObject];
            NSString *trimmed = [top.string stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
            if (!trimmed.length) continue;
            CGRect box = obs.boundingBox;
            [texts addObject:trimmed];
            [lines addObject:@{
                @"text": trimmed,
                @"x": @(box.origin.x),
                @"y": @(box.origin.y),
                @"w": @(box.size.width),
                @"h": @(box.size.height),
            }];
        }
        return sip_dup_json_obj(@{
            @"supported": @YES,
            @"text": [texts componentsJoinedByString:@"\n"],
            @"lines": lines,
        });
    }
}
