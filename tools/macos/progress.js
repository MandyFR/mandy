// A small window that says how far Mandy's first start is (minutes, once): osascript -l JavaScript progress.js <Mandy's log> <the process it goes with>
// It reads the lines `@progress <what> <done> <of so many> <seconds left>` that leonida-native writes (native/apps/game/src/play.rs), shows itself with the
// first of them, and goes when the game begins or that process is gone.  `--read <log>`: only says what it would show, for the tests.
ObjC.import('Cocoa');

const WHAT = { shaders: "Getting the game's programs ready for this Mac, once", pipelines: "Compiling for this Mac's graphics" };

function textOf(path) {
  // (Only the end counts, and the log may be long: 64 KiB of it.)
  const file = $.NSFileHandle.fileHandleForReadingAtPath(path);
  if (file.isNil()) return '';
  const size = file.seekToEndOfFile;
  file.seekToFileOffset(size > 65536 ? size - 65536 : 0);
  const text = $.NSString.alloc.initWithDataEncoding(file.readDataToEndOfFile, $.NSISOLatin1StringEncoding);
  file.closeFile;
  return text.isNil() ? '' : text.js;
}

/// null: nothing to show; 'over': the game has begun.
function read(text) {
  let far = null;
  for (const line of text.split(/\r?\n/)) {
    const p = /^@progress (\w+) (\d+) (\d+) (\d+)$/.exec(line);
    if (p && WHAT[p[1]] && +p[3] > 0) far = { what: WHAT[p[1]], share: Math.min(1, p[2] / p[3]), left: +p[4] };
    else if (line.startsWith('native: ready in')) far = null;
    else if (line.startsWith('native: the game begins')) return 'over';
  }
  return far;
}

function left(seconds) {
  return seconds < 60 ? 'less than a minute left' : `about ${Math.ceil(seconds / 60)} minutes left`;
}

function run(argv) {
  if (argv[0] === '--read') {
    const far = read(textOf(argv[1]));
    return far === null ? 'nothing' : far === 'over' ? far : `${Math.floor(100 * far.share)} % | ${far.what} | ${left(far.left)}`;
  }
  const [log, goesWith] = argv;
  const app = $.NSApplication.sharedApplication;
  app.setActivationPolicy($.NSApplicationActivationPolicyAccessory);
  let window = null, what, bar, rest;
  const label = (y, size) => {
    const l = $.NSTextField.labelWithString('');
    l.frame = $.NSMakeRect(24, y, 412, 22);
    l.font = $.NSFont.systemFontOfSize(size);
    window.contentView.addSubview(l);
    return l;
  };
  while (alive(goesWith)) {
    const far = read(textOf(log));
    if (far === 'over') break;
    if (far && !window) {
      window = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer($.NSMakeRect(0, 0, 460, 120), $.NSWindowStyleMaskTitled, $.NSBackingStoreBuffered, false);
      window.title = 'Mandy';
      window.releasedWhenClosed = false;
      what = label(78, 13);
      rest = label(18, 11);
      bar = $.NSProgressIndicator.alloc.initWithFrame($.NSMakeRect(24, 48, 412, 20));
      bar.indeterminate = false;
      bar.maxValue = 1;
      window.contentView.addSubview(bar);
      window.center;
      window.makeKeyAndOrderFront(null);
      app.activateIgnoringOtherApps(true);
    }
    if (window) {
      if (far) {
        what.stringValue = far.what;
        bar.doubleValue = far.share;
        rest.stringValue = `${Math.floor(100 * far.share)} %, ${left(far.left)}`;
      } else {
        rest.stringValue = 'Starting the game';
        bar.doubleValue = 1;
      }
    }
    // (The window is drawn and moved meanwhile.)
    const until = $.NSDate.dateWithTimeIntervalSinceNow(0.5);
    for (;;) {
      const event = app.nextEventMatchingMaskUntilDateInModeDequeue($.NSEventMaskAny, until, $.NSDefaultRunLoopMode, true);
      if (event.isNil()) break;
      app.sendEvent(event);
    }
  }
}

ObjC.bindFunction('kill', ['int', ['int', 'int']]);
function alive(pid) {
  return !pid || $.kill(+pid, 0) === 0;
}
