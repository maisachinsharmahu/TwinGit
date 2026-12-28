//! Reads the picture that the phone shows: with the camera of this Mac, or
//! from a photo of it. Nothing is recorded and no picture leaves the Mac.

use crate::error::fail;
use crate::{Error, Result};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_av_foundation::*;
use objc2_core_image::{
    CIDetector, CIDetectorAccuracy, CIDetectorAccuracyHigh, CIDetectorTypeQRCode, CIImage,
    CIQRCodeFeature,
};
use objc2_foundation::*;
use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const NO: &str =
    "TwinGit may not use the camera. Allow it in System Settings, Privacy & Security, Camera.";

struct Eye(Sender<String>);

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "TwinGitEye"]
    #[ivars = Eye]
    struct Reader;

    unsafe impl NSObjectProtocol for Reader {}

    unsafe impl AVCaptureMetadataOutputObjectsDelegate for Reader {
        #[unsafe(method(captureOutput:didOutputMetadataObjects:fromConnection:))]
        fn seen(
            &self,
            _o: &AVCaptureOutput,
            all: &NSArray<AVMetadataObject>,
            _c: &AVCaptureConnection,
        ) {
            for o in all {
                if let Ok(code) = o.downcast::<AVMetadataMachineReadableCodeObject>() {
                    if let Some(s) = unsafe { code.stringValue() } {
                        let _ = self.ivars().0.send(s.to_string());
                    }
                }
            }
        }
    }
);

thread_local! {
    /// The live picture on the page.
    static VIEW: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
}

/// Where on the page the picture is shown: left, top, width, height.
pub type Spot = [f64; 4];

struct Carry<T>(T);
// AVCaptureSession may be used from any thread; here it goes from the one that
// made it to the main one, for the picture.
unsafe impl<T> Send for Carry<T> {}
impl<T> Carry<T> {
    fn take(self) -> T {
        self.0
    }
}

fn allowed() -> Result<()> {
    let Some(video) = (unsafe { AVMediaTypeVideo }) else {
        return fail("This Mac has no camera.");
    };
    let now = unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) };
    if now == AVAuthorizationStatus::Authorized {
        return Ok(());
    }
    if now != AVAuthorizationStatus::NotDetermined {
        return fail(NO);
    }
    let (tx, rx) = channel();
    let answer = RcBlock::new(move |yes: Bool| {
        let _ = tx.send(yes.as_bool());
    });
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answer) };
    match rx.recv_timeout(Duration::from_secs(300)) {
        Ok(true) => Ok(()),
        _ => fail(NO),
    }
}

/// Shows the camera in the spot and gives the first text that `good` takes.
pub fn scan<T>(
    parent: fn(MainThreadMarker) -> Option<Retained<NSView>>,
    spot: Spot,
    stop: &AtomicBool,
    good: impl Fn(&str) -> Option<T>,
) -> Result<T> {
    let camera =
        unsafe { AVMediaTypeVideo.and_then(|v| AVCaptureDevice::defaultDeviceWithMediaType(v)) };
    let Some(camera) = camera else {
        return fail("This Mac has no camera. Take a photo of the picture and choose it here.");
    };
    allowed()?;
    let bad = |_| Error("The camera does not start.".into());
    let (tx, rx) = channel();
    let session = unsafe { AVCaptureSession::new() };
    let reader = Reader::alloc().set_ivars(Eye(tx));
    let reader: Retained<Reader> = unsafe { msg_send![super(reader), init] };
    unsafe {
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&camera).map_err(bad)?;
        let output = AVCaptureMetadataOutput::new();
        if !session.canAddInput(&input) || !session.canAddOutput(&output) {
            return fail("The camera does not start.");
        }
        session.addInput(&input);
        session.addOutput(&output);
        let qr = AVMetadataObjectTypeQRCode;
        if !output.availableMetadataObjectTypes().containsObject(qr) {
            return fail("This macOS cannot read such pictures.");
        }
        output.setMetadataObjectTypes(Some(&NSArray::from_slice(&[qr])));
        let queue = dispatch2::DispatchQueue::new("twingit.eye", None);
        output.setMetadataObjectsDelegate_queue(
            Some(ProtocolObject::from_ref(&*reader)),
            Some(&queue),
        );
    }
    let show = Carry(session.clone());
    dispatch2::DispatchQueue::main().exec_async(move || {
        let (session, main) = (show.take(), MainThreadMarker::new().unwrap());
        let Some(parent) = parent(main) else { return };
        let [x, y, w, h] = spot;
        let y = if parent.isFlipped() {
            y
        } else {
            parent.bounds().size.height - y - h
        };
        let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let view = NSView::initWithFrame(NSView::alloc(main), frame);
        let layer = unsafe { AVCaptureVideoPreviewLayer::layerWithSession(&session) };
        if let Some(fill) = unsafe { AVLayerVideoGravityResizeAspectFill } {
            unsafe { layer.setVideoGravity(fill) };
        }
        layer.setCornerRadius(12.0);
        layer.setMasksToBounds(true);
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
        // The box stays in the middle of the window.
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewMinXMargin
                | NSAutoresizingMaskOptions::ViewMaxXMargin
                | NSAutoresizingMaskOptions::ViewMinYMargin
                | NSAutoresizingMaskOptions::ViewMaxYMargin,
        );
        parent.addSubview(&view);
        VIEW.set(Some(view));
    });
    unsafe { session.startRunning() };
    let end = Instant::now() + Duration::from_secs(600);
    let found = loop {
        if stop.load(SeqCst) || Instant::now() > end {
            break fail("Stopped.");
        }
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(s) => {
                if let Some(t) = good(&s) {
                    break Ok(t);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break fail("The camera stopped."),
        }
    };
    unsafe { session.stopRunning() };
    dispatch2::DispatchQueue::main().exec_async(|| {
        if let Some(v) = VIEW.take() {
            v.removeFromSuperview();
        }
    });
    found
}

/// The texts of all QR codes in a picture file.
pub fn read(file: &Path) -> Result<Vec<String>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
    let Some(image) = (unsafe { CIImage::imageWithContentsOfURL(&url) }) else {
        return fail("This file is not a picture.");
    };
    let all = unsafe {
        let how: &AnyObject = CIDetectorAccuracyHigh;
        let how = NSDictionary::from_slices(&[CIDetectorAccuracy], &[how]);
        CIDetector::detectorOfType_context_options(CIDetectorTypeQRCode, None, Some(&how))
            .map(|d| d.featuresInImage(&image))
    };
    Ok(all
        .into_iter()
        .flatten()
        .filter_map(|f| f.downcast::<CIQRCodeFeature>().ok())
        .filter_map(|q| unsafe { q.messageString() })
        .map(|s| s.to_string())
        .collect())
}
