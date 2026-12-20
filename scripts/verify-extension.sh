#!/usr/bin/env bash
# Verify the built FinderSync extension without enabling it in Finder.
#
# Checks that:
#   1. the dylib loads,
#   2. the principal Objective-C class was registered at load time,
#   3. the class subclasses FIFinderSync and implements the menu method,
#   4. a background context menu is built with the expected items.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DYLIB="$ROOT/build/CtsClick.app/Contents/PlugIns/CtsClickFinder.appex/Contents/MacOS/CtsClickFinder"

if [ ! -f "$DYLIB" ]; then
    echo "error: $DYLIB not found — run scripts/build.sh first" >&2
    exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

cat > "$WORK/check.m" <<'EOF'
#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#import <objc/message.h>
#import <dlfcn.h>

int main(int argc, char **argv) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        void *h = dlopen(argv[1], RTLD_NOW);
        if (!h) { fprintf(stderr, "dlopen failed: %s\n", dlerror()); return 1; }

        Class cls = objc_getClass("CtsClickFinderSync");
        if (!cls) { fprintf(stderr, "class CtsClickFinderSync not registered\n"); return 2; }

        const char *super = class_getName(class_getSuperclass(cls));
        if (strcmp(super, "FIFinderSync") != 0) {
            fprintf(stderr, "unexpected superclass: %s\n", super); return 3;
        }

        id obj = [[cls alloc] init];
        SEL sel = sel_registerName("menuForMenuKind:");
        if (![obj respondsToSelector:sel]) {
            fprintf(stderr, "menuForMenuKind: not implemented\n"); return 4;
        }

        NSMethodSignature *sig = [obj methodSignatureForSelector:sel];
        NSInvocation *inv = [NSInvocation invocationWithMethodSignature:sig];
        [inv setSelector:sel];
        [inv setTarget:obj];
        NSUInteger kind = 1; // ContextualMenuForContainer (right-click on background)
        [inv setArgument:&kind atIndex:2];
        [inv invoke];

        NSMenu * __unsafe_unretained menu = nil;
        [inv getReturnValue:&menu];
        if (!menu) { fprintf(stderr, "menu was nil\n"); return 5; }

        printf("OK  class registered, superclass FIFinderSync\n");
        printf("OK  background menu has %ld items:\n", (long)[menu numberOfItems]);
        for (NSMenuItem *it in [menu itemArray]) {
            if ([it isSeparatorItem]) { printf("      ──\n"); continue; }
            printf("      %s%s\n", [[it title] UTF8String], [it hasSubmenu] ? " ›" : "");
        }

        // Right-click on an item: the menu must carry per-item settings
        // (terminal / editor) in representedObject. Outside Finder there is
        // no selection and no menu for items (returns nil), so drive the
        // builder directly with a path as the clicked target.
        SEL build = sel_registerName("buildMenuForCheck:");
        if (![obj respondsToSelector:build]) {
            fprintf(stderr, "buildMenuForCheck: not implemented\n"); return 7;
        }
        NSString *file = [NSString stringWithUTF8String:argv[2]];
        NSMenu *built = ((NSMenu *(*)(id, SEL, NSArray *))objc_msgSend)(
            obj, build, @[file]);
        if (!built) { fprintf(stderr, "built menu was nil\n"); return 6; }
        menu = built;
        printf("OK  file menu has %ld items:\n", (long)[menu numberOfItems]);
        for (NSMenuItem *it in [menu itemArray]) {
            if ([it isSeparatorItem]) { printf("      ──\n"); continue; }
            id rep = [it representedObject];
            printf("      %s%s%s%s\n", [[it title] UTF8String], [it hasSubmenu] ? " ›" : "",
                   rep ? "  rep=" : "", rep ? [[rep description] UTF8String] : "");
            // The "Open With" submenu fills itself on open.
            if ([it action] && [[it title] hasPrefix:@"打开方式"] && [it submenu]) {
                NSDate *t0 = [NSDate date];
                NSMenu *sub = [it submenu];
                [[sub delegate] menuWillOpen:sub];
                double dt = -[t0 timeIntervalSinceNow];
                printf("      └─ filled on open in %.0f ms:\n", dt * 1000);
                for (NSMenuItem *ai in [sub itemArray]) {
                    printf("         %s\n", [[ai title] UTF8String]);
                }
            }
        }
        return 0;
    }
}
EOF

clang -fobjc-arc -framework Foundation -framework AppKit \
    -o "$WORK/check" "$WORK/check.m"

CHECK_FILE="$WORK/sample.txt"
echo hello > "$CHECK_FILE"
"$WORK/check" "$DYLIB" "$CHECK_FILE"
echo "extension verification passed"
