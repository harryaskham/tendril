// The red edge round the window an agent is using.
// osascript -l JavaScript - X Y WIDTH HEIGHT LABEL_FILE PARENT, from the screen's top left.
// It says `up` once it can be seen, and goes when the label file or the parent does.
ObjC.import('AppKit');
ObjC.import('signal');

function run(argv) {
  const [x, y, width, height] = argv.slice(0, 4).map(Number);
  const file = $(argv[4]);
  const parent = Number(argv[5]);
  const line = 4;
  const labelHeight = 26;

  const app = $.NSApplication.sharedApplication;
  app.setActivationPolicy($.NSApplicationActivationPolicyAccessory);

  // AppKit counts from the bottom of the first screen.
  const flip = $.NSScreen.screens.objectAtIndex(0).frame.size.height;
  const target = $.NSMakeRect(x, flip - y - height, width, height);
  let floor = -Infinity;
  for (let i = 0; i < $.NSScreen.screens.count; i += 1) {
    const screen = $.NSScreen.screens.objectAtIndex(i).frame;
    if ($.NSIntersectsRect(screen, target)) floor = Math.max(floor, screen.origin.y);
  }
  const bottom = target.origin.y - line;
  const below = bottom - labelHeight >= floor;
  const room = below ? labelHeight : 0;

  const frame = $.NSMakeRect(x - line, bottom - room, width + 2 * line, height + 2 * line + room);
  const panel = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer(
    frame, $.NSWindowStyleMaskBorderless, $.NSBackingStoreBuffered, false);
  panel.setOpaque(false);
  panel.setBackgroundColor($.NSColor.clearColor);
  panel.setHasShadow(false);
  panel.setIgnoresMouseEvents(true);
  panel.setLevel($.NSStatusWindowLevel);
  panel.setCollectionBehavior(
    $.NSWindowCollectionBehaviorCanJoinAllSpaces | $.NSWindowCollectionBehaviorStationary |
    $.NSWindowCollectionBehaviorFullScreenAuxiliary);

  const red = $.NSColor.colorWithSRGBRedGreenBlueAlpha(0.84, 0.16, 0.16, 1).CGColor;
  const edge = $.NSView.alloc.initWithFrame(
    $.NSMakeRect(0, room, width + 2 * line, height + 2 * line));
  edge.setWantsLayer(true);
  edge.layer.setBorderWidth(line);
  edge.layer.setBorderColor(red);
  edge.layer.setCornerRadius(14);
  panel.contentView.addSubview(edge);

  const words = $.NSTextField.labelWithString($(''));
  words.setFont($.NSFont.systemFontOfSizeWeight(13, $.NSFontWeightSemibold));
  words.setTextColor($.NSColor.whiteColor);
  words.setLineBreakMode($.NSLineBreakByTruncatingTail);
  const label = $.NSView.alloc.initWithFrame($.NSMakeRect(14, below ? 0 : line, 1, labelHeight));
  label.setWantsLayer(true);
  label.layer.setBackgroundColor(red);
  label.layer.setCornerRadius(7);
  label.addSubview(words);
  panel.contentView.addSubview(label);

  let shown = null;
  let isUp = false;
  for (;;) {
    const text = $.NSString.stringWithContentsOfFileEncodingError(file, $.NSUTF8StringEncoding, null);
    if (text.isNil() || $.kill(parent, 0) !== 0) return;
    if (text.js !== shown) {
      shown = text.js;
      words.setStringValue(text);
      words.sizeToFit;
      const size = words.frame.size;
      const most = Math.min(size.width, width - 48);
      words.setFrame($.NSMakeRect(10, 5, most, 16));
      label.setFrameSize($.NSMakeSize(most + 20, labelHeight));
      panel.orderFrontRegardless;
      if (!isUp) {
        isUp = true;
        $.NSFileHandle.fileHandleWithStandardOutput.writeData($('up\n').dataUsingEncoding($.NSUTF8StringEncoding));
      }
    }
    app.nextEventMatchingMaskUntilDateInModeDequeue(
      $.NSUIntegerMax, $.NSDate.dateWithTimeIntervalSinceNow(0.05), $.NSDefaultRunLoopMode, true);
  }
}
