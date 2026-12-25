#!/usr/bin/env python3
"""Writes stubs/: for each library of macOS its name and those of its functions that our programs use. Facts about its interface, nothing of Apple's."""
import sys
from pathlib import Path
F = "/System/Library/Frameworks/{0}.framework/Versions/{1}/{0}"
LIBS = {
    "libiconv": ("/usr/lib/libiconv.2.dylib", "", ""),
    "libobjc": ("/usr/lib/libobjc.A.dylib", "objc_msgSend objc_msgSendSuper objc_getClass objc_lookUpClass objc_getProtocol objc_allocateClassPair objc_registerClassPair objc_disposeClassPair class_addMethod class_addIvar class_addProtocol class_getName class_getInstanceMethod class_getClassMethod class_getInstanceVariable class_getInstanceSize class_getSuperclass class_conformsToProtocol class_isMetaClass class_copyMethodList class_respondsToSelector method_getTypeEncoding method_getImplementation method_getName method_getNumberOfArguments method_getReturnType ivar_getOffset ivar_getTypeEncoding ivar_getName object_getClass object_getClassName object_setClass object_dispose sel_registerName sel_getName protocol_getName protocol_copyMethodDescriptionList protocol_getMethodDescription objc_retain objc_release objc_autorelease objc_retainAutorelease objc_retainAutoreleasedReturnValue objc_autoreleaseReturnValue objc_retainAutoreleaseReturnValue objc_claimAutoreleasedReturnValue objc_retainBlock objc_autoreleasePoolPush objc_autoreleasePoolPop objc_initWeak objc_loadWeakRetained objc_copyWeak objc_moveWeak objc_destroyWeak objc_storeStrong objc_alloc objc_alloc_init objc_begin_catch objc_end_catch objc_exception_throw objc_exception_rethrow objc_terminate objc_sync_enter objc_sync_exit __objc_personality_v0 _objc_empty_cache", "NSObject"),
    "Foundation": (F.format("Foundation", "C"), "", "NSString NSArray NSDictionary NSMutableArray NSAutoreleasePool NSThread NSProcessInfo"),
    "CoreFoundation": (F.format("CoreFoundation", "A"), "CFRelease CFRetain CFDataCreate CFDataGetTypeID CFGetTypeID CFEqual CFHash CFCopyDescription CFStringCreateWithBytes CFStringCreateWithBytesNoCopy CFStringGetTypeID kCFAllocatorDefault kCFAllocatorNull", ""),
    "AppKit": (F.format("AppKit", "C"), "", "NSApplication NSWindow NSPanel NSView NSScreen NSEvent NSColor NSCursor NSPasteboard NSWorkspace"),
    "Carbon": (F.format("Carbon", "A"), "GetEventDispatcherTarget InstallEventHandler RegisterEventHotKey UnregisterEventHotKey", ""),
    "CoreGraphics": (F.format("CoreGraphics", "A"), "CGColorSpaceCreateWithName CGDataProviderCreateWithCFData CGImageCreate CGWindowListCopyWindowInfo", ""),
    "AudioToolbox": (F.format("AudioToolbox", "A"), "AudioQueueNewOutput AudioQueueNewInput AudioQueueAllocateBuffer AudioQueueEnqueueBuffer AudioQueueStart AudioQueueDispose", ""),
    "AVFoundation": (F.format("AVFoundation", "A"), "", ""),
    "QuartzCore": (F.format("QuartzCore", "A"), "", ""),
}
T = "[ arm64-macos, x86_64-macos ]"
to = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name("stubs")
for name, (path, symbols, classes) in LIBS.items():
    inside = "".join(f"\n    {k}: [ {', '.join(v)} ]" for k, v in (("symbols", ["_" + s for s in symbols.split()]), ("objc-classes", classes.split())) if v)
    text = f"--- !tapi-tbd\ntbd-version: 4\ntargets: {T}\ninstall-name: '{path}'\n" + (f"exports:\n  - targets: {T}{inside}\n" if inside else "") + "...\n"
    file = to / (f"{name}.tbd" if name.startswith("lib") else f"{name}.framework/{name}.tbd")
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text)
