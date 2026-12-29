
use super::super::theme::{self, Face};
use super::*;
use pr00fview_core::ports::picture::{Picture, Pictures};
use std::{cell::RefCell, rc::Rc, thread::ThreadId};

/// Answers any path ending in `.png` with one pixel and records the reading thread.
#[derive(Default)]
struct FakePictures(std::sync::Mutex<Vec<ThreadId>>);

impl Pictures for FakePictures {
    fn load(&self, path: &Path) -> io::Result<Picture> {
        self.0.lock().unwrap().push(std::thread::current().id());
        if path.extension().is_some_and(|e| e == "png") {
            Ok(Picture {
                width: 1,
                height: 1,
                bgra: vec![0, 0, 0, 255],
            })
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }
}

/// The warning on screen and each face's error after choosing `path` for the text views.
fn chosen(path: &'static str) -> (Option<String>, Option<String>, Vec<bool>) {
    let pictures = Arc::new(FakePictures::default());
    let seen = Rc::new(RefCell::new(None));
    let (reader, out) = (pictures.clone(), seen.clone());
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.pictures = reader;
        let root = PathBuf::from("backdrop-workspace");
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| v.choose_image(Face::Text, Path::new(path), cx));
        cx.spawn(async move |cx| {
            until(cx, "the chosen image is read", |cx| {
                let loaded = &view.read(cx).nav.look.backdrops[0];
                loaded.image.is_some() || loaded.error.is_some()
            })
            .await;
            cx.update(|cx| {
                let v = view.read(cx);
                let error = v.nav.look.backdrops[0].error.clone();
                *out.borrow_mut() = Some((v.warning_text(), error));
                cx.quit()
            });
        })
        .detach();
    });
    assert_eq!(
        theme::current().backdrop(Face::Text).image.as_deref(),
        Some(path)
    );
    theme::set(theme::Appearance::DEFAULT);
    let ui = std::thread::current().id();
    let reads = pictures.0.lock().unwrap();
    let (warning, error) = seen.borrow_mut().take().unwrap();
    (warning, error, reads.iter().map(|t| *t == ui).collect())
}

/// Opening a workspace starts its navigation anew; the images belong to the window.
#[test]
fn opening_a_workspace_keeps_the_background_images() {
    let seen = Rc::new(RefCell::new(None));
    let out = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.pictures = Arc::new(FakePictures::default());
        let root = PathBuf::from("backdrop-workspace");
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.choose_image(Face::Terminal, Path::new("/pictures/a.png"), cx);
            // Before the image has been read, as at startup.
            v.setup_navigation(cx);
        });
        cx.spawn(async move |cx| {
            until(cx, "the terminal image is read", |cx| {
                view.read(cx).terminal_backdrop().is_some()
            })
            .await;
            cx.update(|cx| {
                let read = view.read(cx).terminal_backdrop().is_some();
                view.update(cx, |v, cx| v.setup_navigation(cx));
                let kept = view.read(cx).terminal_backdrop().is_some();
                *out.borrow_mut() = Some((read, kept));
                cx.quit()
            });
        })
        .detach();
    });
    theme::set(theme::Appearance::DEFAULT);
    assert_eq!(seen.borrow_mut().take(), Some((true, true)));
}

#[test]
fn an_image_is_read_off_the_ui_thread() {
    assert_eq!(chosen("/pictures/a.png"), (None, None, vec![false]));
}

#[test]
fn an_image_that_cannot_be_read_leaves_a_warning() {
    let (warning, error, reads) = chosen("/pictures/gone.jpg");
    assert_eq!(warning, error);
    assert!(warning.unwrap().contains("/pictures/gone.jpg"));
    assert_eq!(reads, [false]);
}
