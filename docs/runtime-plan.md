# Ruvai runtime: plan

Goal: run Roblox's Android client on Linux with Ruvai's own runtime, so Ruvai
no longer depends on Sober. This is the plan to decide on before any runtime
code is written. Nothing here has been started beyond the existing
`ruvai-droid` inspection tools.

## Where we are

`ruvai-droid` today reads the Roblox APK and lists what its native code needs.
Run on the APK Sober installed (x86_64 build):

| Library | Size | Imports | Needs |
|---|---|---|---|
| `libroblox.so` (the engine) | 116 MB | 594 | libc, libm, libdl, liblog, libandroid, EGL, GLESv2, OpenSLES, OpenMAXAL, mediandk |
| `libbacktrace-native.so` | 5 MB | 312 | libc, libm, libdl, liblog, libz |
| 6 small JNI helpers | < 1 MB | 7–86 each | libc, libandroid, libjnigraphics, liblog |

The app also ships about 15 MB of Java bytecode (`classes*.dex`). The engine
is started from Java and calls back into Java through JNI for things like
the window, input, files, display, locale, networking state and web views.

So the runtime has two halves: the **native half** (load the `.so` files and
give them an Android-like C library and system libraries) and the **Java
half** (whatever the engine expects to find on the other side of JNI).

## How the runtime would work

```
Ruvai ──launch──▶ ruvai-runtime (one process per Roblox window)
                    ├─ ELF loader: maps libroblox.so + deps, relocates, runs init
                    ├─ bionic shim: Android libc ABI on top of glibc
                    ├─ system libs: liblog, libandroid, EGL/GLES, OpenSLES, mediandk
                    ├─ JNI: JNIEnv/JavaVM tables + the Java classes Roblox calls
                    └─ platform: window (Wayland/X11), input, audio (PipeWire), files
```

No Android container, no emulator and no JVM: the runtime is an ordinary
Linux program that hosts the engine library, much as Wine hosts Windows
programs.

## Milestones

Each one ends in something testable **without logging in** (see Testing),
and each is a point where we can stop.

### M1: ELF loader (about 4–8 weeks) — loader done 2026-12-19
- Map `PT_LOAD` segments, apply relocations (`RELATIVE`, `GLOB_DAT`,
  `JUMP_SLOT`, `64`, TLS), resolve symbols against our own tables, run
  `DT_INIT`/`init_array`, and support `dlopen`/`dlsym` from inside.
- First test with small `.so` files we build ourselves with the Android NDK,
  then load `libroblox.so` far enough to call `JNI_OnLoad` with a stub VM.
- **Done when:** libroblox.so loads, every import resolves (to a real
  function or a logged stub), and `JNI_OnLoad` returns.
- **Status:** `ruvai-droid::loader` maps and relocates all of Roblox's
  libraries (libroblox.so: 594,558 relocations from Android's packed APS2
  format in about 0.3 s; all 594 imports resolved to labelled stubs).
  Tested end to end on a library we build ourselves (relocations,
  constructors, calls, stubs). Roblox's own code has **not** been run:
  its 2,378 constructors need the bionic basics from M2 first, so
  `JNI_OnLoad` moves to the start of M2.
  Try it: `cargo run -p ruvai-droid --example load_so -- libroblox.so`.

### M2: Bionic shim (about 2–4 months, the biggest piece)

**Progress (2026-12-19):** `ruvai-droid::bionic` + `shim/bionic.c`. Of
libroblox.so's 594 imports, 346 pass through to glibc, 57 to libm and 91 to
the host's EGL/GLES; the rest go to adapters. Adapters written so far:
logging, system properties, errno, fortify `_chk` calls, `sysconf`
numbering, 8-byte signal sets and `sigaction`, `setjmp`/`longjmp` sized for
bionic's buffer, `getaddrinfo` field order, semaphores, `strerror_r`,
bionic's built-in `__sF` streams, and our own `dlopen`/`dlsym`/`dladdr`/
`dl_iterate_phdr`. Unresolved weak imports become 0, as on Android.
**Result: all 2,378 engine constructors run (about 32 ms) and the process
exits cleanly**, sandboxed with no network (`unshare -rn`), no login, no
window. **libandroid (2026-12-20):** `ruvai-droid::android` provides assets
read from the APK (`AAssetManager`/`AAsset`, including
`openFileDescriptor` on the APK for uncompressed entries), `AConfiguration`
(en-US, desktop-sized) and a real `ALooper` on epoll + eventfd; stubs went
from 61 to 38. Left for M4: `ANativeWindow`, `AImageReader`/`AHardwareBuffer`
and mediandk (`AMediaCodec`/`AMediaFormat`).
Try it: `examples/run_init.rs <lib dir> <base.apk>`.
- Android's C library differs from glibc in struct layouts (`stat`,
  `pthread_*`, `FILE`), errno access, TLS slots, the stack-protector guard,
  `__system_property_get`, `android_set_abort_message` and more.
- Write it as a table of the 594 imports: most map straight to glibc, some
  need a wrapper, a few need real work (threads, signals, TLS).
- **Done when:** engine start-up runs through its own init code (logging,
  threads, file access) with no stubbed function being hit.

### M3: JNI and the Java side (about 2–3 months)

**Progress (2026-12-20):** `ruvai-droid::jni` is a full JNIEnv/JavaVM with no
JVM behind it: classes, strings, instances with fields, object and primitive
arrays, and every Call…Method form (variadic ones in `shim/jni.c`, arguments
decoded from the C `va_list`). Java methods are Rust handlers registered by
class/name/signature (`jni::java`); unhandled ones return safe defaults and
are listed. **`JNI_OnLoad` now runs to completion with zero gaps**: no
unhandled Java calls, unset fields or missing JNI functions (locale,
signed-out user, timestamps, class loader, a generic Linux
`DeviceStaticParams`). The engine exposes 597 `Java_…` entry points; next is
calling the startup ones (`nativeSetAssetPath`, `nativeInitFastLog`,
`nativeAppBridgeV2InitWithParams`, …) in the order the Android app does,
which means reading that order from the APK's Java code.

**Startup order (read from the APK's Java code, 2.750.2046, 2026-12-20).**
The app uses Google's GameActivity, so after a few Java-side calls the
**engine drives start-up itself** from its own `android_main` thread and
calls back into Java. In order:

1. `RobloxApplication.onCreate` (GameActivity path):
   `System.loadLibrary("roblox")` (→ `JNI_OnLoad`), then
   `JNIAAssetManagerSetup.initNative(AssetManager)`, then
   `LocalStorageManager.initStorageManagerNativeV3(AssetManager, filesDir, cacheDir)`,
   then `JNIBaseUrlProtocol.init` / `JNIWebLoginProtocol.init` (flag-gated).
2. `MainGameActivity.onCreate`, before the window exists, via `og.k0.s()`:
   `NativeSettingsInterface.nativeSetExceptionReasonFilename("exception_reason.txt")`,
   `nativeSetBaseUrl`, `nativeSetRobloxChannel`,
   `nativeOverrideChannelPlatformName("GoogleAndroidApp")`,
   `nativeSetCacheDirectory`, `nativeSetFilesDirectory`,
   **`nativeInitFastLog`**, `nativeSetRobloxVersion("2.750.2046")`, then
   `nativeInitCrashpad(...)`. **We skip Crashpad:** it uploads crash reports
   to Roblox, and an honest runtime has no business doing that.
3. Still in `onCreate`: `MainGameActivity.nativeSetAssetPath(path)`, then
   `nativeEnableVersionBFlagCache(bool)`.
4. `GameActivity.onCreate`:
   `initializeNativeCode(filesDir, obbDir, externalDir, AssetManager, savedState, Configuration)`
   returns a handle and starts the engine's `android_main` thread, then
   `setInputConnectionNative(handle, …)`. Lifecycle follows:
   `onStartNative`, `onResumeNative`, and once a surface exists
   `onSurfaceCreatedNative` / `onSurfaceChangedNative` (that's M4).
5. From then on the **engine calls Java** (all `@Keep`):
   `MainGameActivity.bootstrapTheApp()` → Java answers with
   `NativeSettingsInterface.nativeSetDeviceInfo(DeviceParams)` and
   `MainGameActivity.nativeAppBridgeSetInitParams(InitParams{baseURL, userAgent, …})`;
   `NativeHelper.gameActivity_getShellFlagKeys()`;
   `gameActivity_onFlagsLoaded(ByteBuffer json)` → Java answers with
   `FlagJniInterface.nativeInitializeNativeFlags(String[])` and
   `NativeAppBridgeInterface.setEnableConnectivityV2ForAndroid(bool)`
   (or `gameActivity_onFlagsFailed()` when flags can't be fetched, which is
   what a no-network sandbox run should hit);
   then `gameActivity_onEngineInitialized()`, `gameActivity_onAppReady(…)`,
   `gameActivity_onHomePageLoaded()`.

The `NativeGLInterface.nativeAppBridgeV2*` / `nativeGameGlobalInit` /
`nativeInitClientSettings` calls belong to the older `ActivityNativeMain`
path and are **not** used when GameActivity is on.

So the M3 driver is: steps 1–4 from Rust, a Java `MainGameActivity` and
`NativeHelper` whose handlers do what step 5's Java does, and a check that
the run reaches `onFlagsFailed` (offline) or `onEngineInitialized`.

**Driver done (2026-12-20):** `ruvai-droid::startup` runs steps 1–4 and
answers step 5. Sandboxed with no network it now goes: Java-side calls →
`initializeNativeCode` → the engine's `android_main` thread starts
(`NativeEngine initializing`) → `bootstrapTheApp` → our `nativeSetDeviceInfo`
+ `nativeAppBridgeSetInitParams` → `APP_CMD_START` / `APP_CMD_RESUME` → the
engine tries to fetch flags from the CDN, can't (no network), and calls
**`onFlagsFailed`**, as expected offline. No unhandled Java calls, unset
fields or missing JNI functions. Fixes this needed:
- the asset path is `<assets>/content/` (trailing slash); the engine looks
  for `android/` next to `content/` and threw `boost::filesystem` errors
  otherwise;
- the UI thread needs an `ALooper` (GameActivity hangs its message pipe off
  it) and has to keep polling it;
- **one JNIEnv per thread**, as on Android: the engine wraps a thread's env
  by swapping in a patched copy of the function table, and its
  `ExceptionCheck` hook calls the real one through another env; with one
  shared env the hook called itself until the stack ran out;
- GameActivity's lifecycle calls (`onStartNative`, …) come from
  `RegisterNatives`, not exports.

Try it: `run_init <lib dir> <base.apk> --start <unpacked assets/> <work dir>`
(set `RUVAI_TRACE_STARTUP=1` to see each call as it happens).
**Past the flags, still offline (2026-12-20):** the engine reads
`<cache>/cache/flag_cache.dat` (zstd JSON, the same file Sober keeps at
`cache/sober/cache/`) before trying the CDN. Seeded with a copy of Sober's
(re-copy it each run: the engine renames it to `flag_cache_backup.dat`), it
logs `loaded from flag cache … Skipping blocking CDN fetch` and calls
**`onFlagsLoaded`** with no network at all. The driver then does what Java
does next: `nativeInitializeNativeFlags`, `setEnableConnectivityV2ForAndroid`,
and on the UI thread `cf.i` case 11 (`nativeSetAppPreviousExitReasons` with
an empty list, `nativeSetHttpClientProxy("", 0)`,
`nativeSetPreferencesFile("prefs")`; FMOD's Java side, the hang monitor and
analytics left out). Also added: real `PlatformParams` (keyboard + mouse, no
touch, dpiScale 1.5, 531×299 mm), a full `Configuration` (landscape, 240 dpi,
1280×720 dp, dark, en-US), `Resources.getDisplayMetrics`, `LocaleList`, the
signed-out user's name getters, `NativeFlagsInitResult`, and
`PlatformSystemDialogHandler.INSTANCE`. Run: milestones `bootstrapTheApp →
getShellFlagKeys → onFlagsLoaded → afterFlagsLoaded`, nothing unhandled.

The engine then logs `continueAfterFlagsLoaded_` and waits: its next steps
(`nativeActivity_onSurfaceChanged` → `initEngine_` → `initializeLuaApp_` →
`startLuaApp_`, which is what reports `onEngineInitialized`) start from
`APP_CMD_INIT_WINDOW`. **M3 is done; next is M4, the window.**

**M4 window, first pass (2026-12-20):** `ruvai-droid::window` makes
`ANativeWindow` an X11 window (XWayland on Wayland desktops; libX11 and
libEGL are opened at run time) and translates the EGL calls that take
Android types: `eglGetDisplay(EGL_DEFAULT_DISPLAY)` → the X11 platform
display, `eglCreateWindowSurface(ANativeWindow*)` → the X window,
`eglChooseConfig` minus `EGL_RECORDABLE_ANDROID` /
`EGL_FRAMEBUFFER_TARGET_ANDROID`, and `eglGetProcAddress` / `dlsym` on the
host libEGL return ours for those names. `libvulkan.so` is hidden for now
(`RUVAI_DROID_VULKAN=1` lets it through) so the engine picks GLES. The
driver opens the window right after `onResume`, as Android does, and sends
`onSurfaceCreatedNative` → `onSurfaceChangedNative` (RGBA_8888) →
`onWindowFocusChangedNative`; resizes go through `onSurfaceChangedNative`.

Result, still offline and signed out: an OpenGL ES 3.2 context on the host
Mesa driver, shaders compile, the Lua app starts, and milestones run
`onEngineInitialized → appUpgradeStatus (no upgrade needed) → onGameLoaded 0
→ onAppReady → onLandingPageMount`. The window shows Roblox's own loading
screen (live, animating), which waits on the network. Fixes on the way:
- `DeviceParams.osVersion` is the API level (`SDK_INT`, "34"), not the
  release ("14"): with "14" the app showed "Roblox no longer supports
  Android 6 and 7" and refused Vulkan.
- Landing-page answers: `getAllocatableBytes` (statvfs), physical screen
  size, `NewDirectByteBuffer`/`GetDirectBufferAddress`/`Capacity`,
  `identityHashCode`, locale script/variant, no system theme, no upgrade key,
  `FacialAgeEstimationProtocol.INSTANCE`, OTA patch and orientation callbacks.

Known: Mesa rejects a few terrain/grass shaders (implicit int→float
conversions Android drivers accept); the app UI doesn't need them. Mesa
picked the Intel iGPU over the AMD card (set `DRI_PRIME=1` to choose).

Try it: `run_init <lib dir> <base.apk> --start <assets/> <work dir> --window`
(`RUVAI_RUN_SECONDS` sets how long it runs).

**Online, signed out (2026-12-20, with the user's OK):** with network the
landing page loads from Roblox (logo, game art, Create Account / Sign In).
The upgrade check passes (`result=0`, status 3: no upgrade recommended or
required). New answers it needed: `android.os.Build` fields (honest and
generic: "Ruvai", not a real phone), `Debug.isDebuggerConnected` (false),
`setBrowserTrackerId`.

**Input (2026-12-20):** the window turns X11 events into Android terms
(mouse: `SOURCE_MOUSE` actions, buttons, scroll; keys: Linux scancode →
`KEYCODE_*` as in Generic.kl, X modifiers → `META_*`). They go to the
engine the way the app's `zj.q` / `MainGameActivity` route them, **not**
GameActivity's input queue (the engine accepts events there but the UI
ignores them): mouse → `NativeInputInterface.nativePassMouseMove(x, y, dx,
dy)` / `nativePassMouseButton(x, y, down, actionButton − 1)` /
`nativePassMouseWheel(x, y, vscroll)`, all in dp (px ÷ density); keys →
`NativeGLInterface.nativePassKeyEvent(down, scanCode, keyCode, repeat)`
(the app's path when Configuration reports a QWERTY keyboard that isn't
hidden). Checked: a click on Sign In opens the sign-in form (no login
attempted). Still to do: text entry into text boxes (GameTextInput /
`gameActivity_showKeyboard`), mouse lock for games (pointer capture and
relative motion when `nativeGetMainWindowIsMouseLockedCenter`), gamepads.
`RUVAI_TRACE_INPUT=1` logs what's sent.

**Vulkan (2026-12-20):** `ruvai-droid::vulkan` sits in front of the host
loader: `vkEnumerateInstanceExtensionProperties` adds
`VK_KHR_android_surface` (when the host has `VK_KHR_xlib_surface`),
`vkCreateInstance` enables Xlib's surface in its place,
`vkCreateAndroidSurfaceKHR` becomes `vkCreateXlibSurfaceKHR` on our window,
and `vkGetInstanceProcAddr` (also via `dlsym` on the engine's libvulkan
handle) hands these out. Vulkan is now the default (`RUVAI_DROID_GLES=1`
forces GLES). Result: the engine picks the AMD card on its own (RADV
POLARIS11, Vulkan 1.4), makes a 3-image FIFO swapchain (format 44,
B8G8R8A8_UNORM) at 1280×720, loads the precompiled `vulkan_mobile` shader
pack (2811 shaders, so the GLES compile failures don't apply), draws the
landing page, and a click on Sign In works. `libcamera2ndk.so` is probed and
missing; the engine carries on without a camera.

**Text input (2026-12-20):** works. The engine takes the overlay route
(`handleTextBoxFocused_AndroidLayer_`, as on phones; the GameTextInput route
is never chosen on this build): on focus it calls
`NativeHelper.gameActivity_showKeyboard(box, showNative, text, info)`, where
the app lays its `RbxKeyboard` EditText over the box. `ruvai-droid::text`
plays that field's part (text, cursor, Backspace/Delete, arrows, Home/End,
Ctrl+word moves, Enter, Escape). What makes it stick:
- after each edit, `syncTextboxTextAndCursorPosition2(text, cursor)` (the
  app's TextWatcher runs after the edit, so the *new* state), then
  `nativePassText(box, text, false, cursor)`, which the engine ignores
  (with `true` it commits and releases focus, like the IME's Done);
- **GameActivity must hear that the input method is up**
  (`onSoftwareKeyboardVisibilityChangedNative(handle, true)` on focus,
  `false` after): until then the engine drops the synced text;
- `String.getBytes(charset)` is how the engine reads the jstring.
While a box has focus the engine doesn't draw its text (the app's field on
top shows it); it appears once focus moves. A live view needs our own
overlay over the box (`NativeTextBoxInfo` has its rect, font size, colour).
Paste (Ctrl+V) isn't wired yet.

`RUVAI_FLAG_OVERRIDES='{"Flag":"Value"}'` passes local overrides through
`MainGameActivity.nativePreloadFlagOverrides` before the flags load (checked
in a debugger: the value changes). The runtime needs none itself.

**Sign-in (2026-12-20, test account from the user):** typing the username
and password and pressing Sign In sends `POST auth.roblox.com/v2/login`;
Roblox answers 403 "Challenge is required", and the app wants to show the
challenge in an Android WebView (`APP_READY` notification with data
`ChallengeHybridWebView`). We have no WebView, so the screen goes blank.
Options: a real browser view (WebKitGTK) bridged to the app's hybrid
challenge protocol, so the person solves it themselves; or sign in with a
session Ruvai already has (cookie) and skip the form. Never automate or
bypass the challenge.

**Web pages / sign-in challenge (2026-12-20):** the app's
`WebViewProtocol` runs over the engine's message bus (protocol `WebView`):
`ruvai-droid::webview` answers `isAvailable` (`{"available": true}` when
WebKitGTK loads), subscribes to `openWindow` / `mutateWindow` /
`closeWindow` (`MessageBus.doSubscribeRaw` with `RawCallback`s), binds
`MemStorage` `BrowserService.ExecuteJavaScript`, and calls
`initializeAndroidWebViewProtocol`, as the app's constructor does.
`ruvai-droid::browser` is the window: host WebKitGTK 4.1 (GTK 3), opened at
run time; pages get `__globalRobloxAndroidBridge__.executeRoblox(json)` in
every frame (→ `signalJavascriptCallback`), engine JavaScript runs once the
page has loaded, the user agent is the app's format with our device details,
navigation follows the engine's `isKnownTrustedDomain`, and closing the
window publishes `handleWindowClose`. GTK runs on the main thread from the
runtime's loop.

Checked with the test account: Sign In → `openWindow`
`https://www.roblox.com/challenge/cdn/hybrid?…&app-type=android` → the page
loads, initialises and shows Roblox's "Press and hold" human check in a
"Security" window. The page also asks the app for a Play Integrity token
(`getIntegrityToken`); the engine answers with nothing (we have no Google
attestation and don't fake one) and the page carries on. The check itself is
for the person to answer; whether login then completes is the next thing to
confirm.

**Signed in (2026-12-20):** confirmed with the test account. Roblox asked
for two checks in a row (a captcha, then the press-and-hold one); the user
passed both in the browser window; each `challengeCompleted` went to the
engine, the app retried the login, and it reached the Home page
(`APP_READY` `Home`, `RootSwitchNavigator`). The session lives in the run's
work directory (scratch, for testing).

**Staying signed in:** the engine calls
`MainGameActivity.syncCookiesFromEngine()` when its cookies change; the app
copies the `roblox.com` ones from `nativeGetCookiesInNetscapeFormat` into
Android's cookie store and hands them back at the next start with
`nativeSetMultipleCookies` (`oj.a0`, `og.k0`). `ruvai-droid::cookies` does
the same with `files/ruvai_cookies.json` (mode 0600), synced on that call
and on exit. Without it the restarted engine has no session cookie and
signs the account out. Checked: a restart opens straight to Home.

**Playing (2026-12-20):** Home → a game's page → Play joins a live server
(RakNet/RNA transport, replicator, `onGameLoaded` with the place id) and the
game runs: 3D world on Vulkan, other players, the game's UI.

**Desktop mode:** the runtime describes what Android reports for a phone
driving a monitor with a keyboard and mouse: 1280x720 px at 160 dpi (scale
1.0, so 1280x720 dp; it was 1920x1080 at 1.5, which scaled the window's UI
up 1.5x), `Configuration` keyboard QWERTY / not hidden, touchscreen
NOTOUCH, `PlatformParams` isKeyboardDevice / isMouseDevice and not
isTouchDevice. The app then lays out like a PC (four-tile rows on Home),
and games get the PC controls: no thumbstick or jump button, a crosshair
mouse cursor, hotbar number keys, "Movement Mode: Default (Keyboard)".

**Mouse lock:** the app polls
`NativeInputInterface.nativeGetMainWindowIsMouseLockedCenter()` and, while
it's true, captures the pointer and passes relative motion as
`nativePassMouseMove(lastX, lastY, dx, dy)` (`zj.j`, `zj.i`). The runtime
polls it each pass of the UI loop; while locked and focused the X window
grabs the pointer, hides the cursor (XFixes), measures motion from the last
position and warps back to the middle when it strays a quarter of the
window (skipping the warp's own event). XWayland turns hide + warp into a
real pointer lock. Checked in RIVALS (first person): locked in matches,
freed in menus. The UI loop now wakes on X input (the X socket is watched
by the main looper) and waits at most 16 ms while the window is up.

**Sound:** the engine's FMOD tries AAudio, OpenSL ES, then
`org.fmod.AudioDevice` (Java `AudioTrack`: `init(channels, rate, block,
blocks)`, blocking `write(pcm16, len)`, `close()`). `ruvai-droid::audio`
implements that class on PulseAudio's simple API (PipeWire serves it), so
FMOD's mixer writes straight to it; `supportsAAudio` says false. Checked:
"audio 2ch 48000 Hz", no FMOD errors, game sound plays.

**Live text:** the app draws an `EditText` over the focused box from
`NativeTextBoxInfo` (dp position/size, font size, colour, alignment,
padding; re-read with `nativeGetTextBoxInfo` after
`onLuaTextBoxPropertyChanged`). `ruvai-droid::overlay` is an X child
window of the game window at that rectangle, drawn with Xft: text, caret,
horizontal scroll, dots for password input types. Checked on the Home
search: the typed text shows as you type and suggestions follow it.

**Resizing:** X `ConfigureNotify` → `onSurfaceChangedNative`; the engine
recreates its Vulkan swapchain and lays out again (five tiles across at
1600x900, three at 960x600). The configuration's dp size follows.

**Gamepad:** with a hardware keyboard reported, the app sends every key,
controller buttons included, through `nativePassKeyEvent`, and sticks,
triggers and the d-pad through `nativeGamepadAxisEvent` (axes 0/1, 11/14,
17/18, 15/16, Y flipped). On connect it declares the supported keys and
axes, then `nativeGamepadConnectEventWithGamepadType` (type from the name:
Xbox 3, DualSense 2, DualShock 1). `ruvai-droid::gamepad` reads controllers
with SDL2's game-controller API (dlopen, so any pad SDL knows is mapped
the same way), turns state changes into those calls, and only forwards
input while the window has focus. Checked: an Xbox-mode pad connects as
type 3 and the app switches to its controller UI hints.

**Paste:** Ctrl+V / Shift+Insert while a text box is focused asks the X
server for the CLIPBOARD as UTF-8 and inserts the text at the caret, then
tells the app as typed text does.

**Speed:** the JNI trace is formatted only while it has room (it was
formatting every call), Java method handlers and input symbols are looked
up once and cached, and the dev profile builds this crate with
optimisation.

**Starting from the launcher:** the `ruvai-droid` program (shipped next to
`ruvai`) takes `--apk --home --cache`, the account and the launch URI.
- The engine (`lib/x86_64/libroblox.so`, in the `split_config.x86_64.apk`
  next to `base.apk`) and `assets/` are unpacked once per APK version.
- Each account has a profile under `DroidProfiles/<user id>`. The core
  redeems the launch ticket (`authentication-ticket/redeem`) into the
  profile's own session, as the desktop player does, and the runtime
  records the account in the app's storage (`appStorage.json`: `UserId`,
  `Username`, `DisplayName`); with a cookie alone the app shows its sign-in
  screen.
- The URI's `placelauncherurl` becomes the app's deep link,
  `roblox://experiences/start?placeId=…` (`&gameInstanceId=` for a server,
  `&linkCode=`/`&accessCode=` for private servers, `?userId=` to follow).
  Once `gameActivity_onHomePageInteractive` fires it is published on the
  message bus under `JNILinkingProtocol.getDetectURLId()` with
  `{getUrlKey(): link}`, as `LinkingProtocol.f()` does. (The cold-start
  hand-off, `JNIBaseUrlProtocol.maybeHandleColdStartProtocolLaunch`, didn't
  take the link.)
- SIGTERM (how Ruvai stops a client) leaves the loop and saves the session.
- The launcher follows the client through the app's own
  `*_Player_*.log` files in the profile.
Checked: a fresh profile, launched through the core with a ticket, signs
in on its own session, opens Home and joins Natural Disaster Survival.

**Fixes from play:**
- Controller buttons go through `nativeGamepadButtonEvent(device, keycode,
  down)`: the game view's key listener (`zj.h`) takes them before the
  activity's keyboard path. Sticks were already right.
- Mouse lock: the pointer grab's result is checked (and retried), and the
  window gets a blank cursor as well as XFixes hiding.
- F11 toggles full screen (`_NET_WM_STATE_FULLSCREEN`).

**Frame rate:** the engine caps frames to the display and builds its frame
rate options from `nativePassCurrentDisplayRefreshRate` /
`nativePassSupportedRefreshRates`, which the runtime now sends from XRandR
(the monitor the window is on; rechecked every 2 s). Its own default target
is 60; Ruvai's cap (`DFIntTaskSchedulerTargetFps`) lifts it. Measured in
Natural Disaster Survival on a 165 Hz monitor: 60 fps by default, 165 with
the cap at Unlimited. The engine presents with `IMMEDIATE`; the Vulkan
layer counts presents (fps in the run's log) and would switch FIFO to
mailbox when the cap is above the display.

**Mods and flags:** Ruvai's mod set is written to `<profile>/asset_overlay`
(Sober's code), and the runtime builds `<profile>/assets` from it: folders
without mod files are symlinks into the shared unpacked copy. FastFlags go
in through `nativePreloadFlagOverrides`. Draw-distance candidates for the
FRM: `DFIntFRMFinalDistanceMinStuds`, `DFIntFRMFinalDistanceMaxStuds`,
`FIntFRMDrawDistanceScalePercent` (confirmed in play 2026-12-20: it multiplies the level's distance; `DFIntFRMFinalDistanceMinStuds` does nothing).

**Console interface:** `InitParams.isPotato` is the app's leanback (Android
TV) check; Ruvai's "Console interface" setting turns it on (and Sober's
`use_console_experience`).

**Speed:** each APK's zip index is read once instead of on every asset open.

**Next:** confirm the draw-distance flags in play, packaging checks (the
Flatpak build with X11, PulseAudio and input devices), camera/video
(mediandk), and longer play tests.
- A native `JNIEnv`/`JavaVM` implementation (function tables, local and
  global refs, strings, arrays, exceptions).
- Find which Java classes and methods the engine actually uses by scanning
  `RegisterNatives`/`FindClass`/`GetMethodID` calls and the dex files, then
  implement those in Rust (activity, context, asset manager, display
  metrics, locale, clipboard, keyboard, and so on).
- **Done when:** the engine's Java-facing start-up completes and it asks for
  a window.

### M4: Platform (about 2–3 months)
- Window: give the engine an `ANativeWindow` backed by a Wayland/X11 window.
  EGL/GLES map onto the host's Mesa/NVIDIA drivers; Vulkan (if the engine
  opens it) means translating the Android surface extension.
- Input: keyboard, mouse (and pointer lock), gamepad, mapped to the
  engine's Android input events.
- Audio: OpenSLES on top of PipeWire. Video: mediandk/OpenMAXAL (can start
  as stubs).
- Files: APK assets, app data folder, and the asset overlay for mods
  (today's Sober overlay logic carries over).
- **Done when:** the Roblox app UI draws in a window and responds to input,
  still logged out.

### M5: Into a game (open-ended)
- Log in, join, network, and performance work.
- This is the first milestone that needs an account (see Testing).

**Total:** roughly 9–15 months of focused work before M5. I can write most
of the code quickly, but each milestone needs many rounds of running the
client, reading crashes and fixing them, and that is where the time goes.

## Risks and hard limits

- **Anti-tamper and integrity checks.** The Android client may check that
  it's running on a genuine device or an unmodified install. The runtime
  will be a faithful environment (like Wine), and it will **not patch the
  client or spoof or bypass anti-cheat or integrity checks**. If the client
  refuses to run in an honest environment, that's where the runtime stops,
  and Sober stays.
- **Accounts.** Roblox may treat an unknown client as suspicious. That's
  why testing stays logged out until M5, and M5 uses a throwaway account.
- **Updates.** Roblox ships a new client often. Each update can move the
  goalposts (new imports, new Java calls). M1–M3 should be data-driven
  (generated tables) so updates mean regenerating, not rewriting.
- **Stability of your PC.** The earlier freeze happened when several Sober
  instances ran at once. Runtime tests run one at a time, under memory and
  CPU limits (a cgroup or `systemd-run --user --scope -p MemoryMax=...`),
  with a timeout.
- **Graphics drivers.** GLES on desktop drivers usually works; differences
  show up as rendering bugs that take time to chase.

## Testing policy

- **No logins** until M5: tests load, initialise and draw the logged-out app
  only.
- One runtime process at a time, resource-limited, with a timeout.
- Each milestone gets automated tests (loader and shim unit tests on our own
  NDK-built libraries) so later work doesn't break earlier work.

## Alternatives

| Option | Status |
|---|---|
| Keep Sober (today) | Works. Closed source, and Ruvai depends on it. |
| Waydroid (full Android container) | Heavy, needs a kernel module, and Roblox runs poorly in it. |
| Wine + Windows client | Roblox's Windows anti-cheat blocks it. |
| **Own runtime (this plan)** | Months of work; may stop at the integrity limit above. |

## Decision points

1. **Now:** start M1, or not.
2. **After M1:** the full list of what the engine imports and calls is known.
   Re-estimate M2–M4 with real numbers.
3. **After M3:** the integrity question is usually answered here, since the
   client either starts in our environment or it doesn't.

Until the runtime reaches M5, Ruvai keeps launching through Sober.

## Roblox APK (2026-12-20)

Sober is no longer used at all: Ruvai Droid is the only Linux engine, and
Ruvai manages the APK itself (`crates/ruvai-core/src/engine/roblox_apk.rs`).

- **Source:** APKPure's API (`api.pureapk.com/m/v3/cms/app_version`, with
  `x-abis: x86_64`, as EFF's apkeep does). It serves a universal APK
  (arm64, armv7 and x86_64 libs, ~240 MB) or sometimes an XAPK of splits.
  It trails Google Play by about one release (2.749.1427 while Play had
  2.750.2046). Aurora Store's anonymous Play accounts were considered and
  rejected: the shared token dispenser is often blocked or down.
- **Trust:** `engine/apksig.rs` verifies APK Signature Scheme v2 against
  Roblox's pinned key (SPKI SHA-256 `ca8dde72…fa3b`, certificate
  "O=Roblox Corporation, OU=Mobile", SHA-1 `f450e842…3b38`), including the
  1 MiB chunk digests of the whole file. ~3 s for 240 MB.
- **Version:** the runtime reads `versionName` from the APK's binary
  manifest (`ruvai-droid/src/manifest.rs`) and reports that, instead of the
  2.750.2046 it was written against.
- **First run:** Sober's existing download is copied over once if present.

### After an update (2026-12-20)

- **CA bundle.** The engine's HTTPS trusts only `files/exe/cacert.pem`, which
  the app's Java copies from the APK's `assets/ssl/cacert.pem`. Without it
  every CDN request fails in ~20 ms with `HttpError: Unknown`. A warm flag
  cache hid this until a profile had none (new profile, new version, or
  tombstone 0 after a killed run) → `onFlagsFailed`. The runtime now copies
  the bundle at every start.
- **Home-page signal.** 2.749 never calls `onHomePageLoaded` /
  `onHomePageInteractive` (2.750 does). A pending deep link now also goes out
  10 s after `onAppReady`.
- **Mods.** `mods::collect_for_apk` builds the set for one version (icon
  recolours keyed `android-<version>`); after each install,
  `roblox_apk::mod_report` checks it against the version's assets: files that
  matched in the previous version but not this one are reported as lost
  (Settings → Roblox). 2.749 ↔ 2.750: 169 replaced, 0 lost; in game all 170
  overlay files reach the asset view. Old versions' unpacked copies are
  pruned with the APKs.
- **Mods through AAssetManager.** In game the engine reads many assets
  (cursor, `android/textures/sky`, FoundationImages/LuaApp sprite sheets,
  fonts) through AAssetManager, not the asset folder: those came straight
  from the APK, so the cursor, sky and some icon mods never showed. The asset
  manager now serves overlay files first. Top-bar icons are the BuilderIcons
  font, coloured by the (compiled-in) Lua UI: the PNG recolour can't reach them.
- **Icon font recolour.** Correction to the above: the top bar's icons *are*
  the BuilderIcons font, but the APK's copy is unused. The UI downloads a
  newer one by asset id (Regular 105641776645628, Filled 139601895691789)
  into `cache/rbx-storage` (`RBXH` entries: body checksum is xxHash32, seed
  0xc4e564, checked on read; a bad one means a fresh download). Before each
  launch `icon_cache::apply` swaps the cached fonts for COLR v0 colour
  versions (`colorfont`; gradients as 6 clipped bands), keeping the
  downloads in `<profile>/ruvai-icon-fonts` to restore when the recolour is
  off. The engine draws COLR v0 glyphs in their colours. A font Roblox
  fetches for the first time is recoloured from the next launch.
