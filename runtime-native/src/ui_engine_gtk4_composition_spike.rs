use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::accessible::AccessibleExtManual;
use gtk4::prelude::*;

use crate::skia_backend::{Op, SkiaRenderer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitTarget {
    NativeButton,
    SkiaSurface,
    Other,
}

#[derive(Clone, Copy, Debug)]
struct ProbeResult {
    hit_before_reorder: HitTarget,
    hit_after_reorder: HitTarget,
    button_focused: bool,
    surface_resized: bool,
    drawing_clipped: bool,
    transformed: bool,
    scale_factor: i32,
}

fn hit_target(
    fixed: &gtk4::Fixed,
    button: &gtk4::Button,
    area: &gtk4::DrawingArea,
    x: f64,
    y: f64,
) -> HitTarget {
    let mut picked = fixed.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(widget) = picked {
        if widget == button.clone().upcast::<gtk4::Widget>() {
            return HitTarget::NativeButton;
        }
        if widget == area.clone().upcast::<gtk4::Widget>() {
            return HitTarget::SkiaSurface;
        }
        picked = widget.parent();
    }
    HitTarget::Other
}

#[test]
fn gtk4_sibling_composition_preserves_order_input_clip_and_accessibility() {
    gtk4::init().expect("GTK4 must initialize under the test display");

    let app = gtk4::Application::builder()
        .application_id("org.noctivue.ui_engine_composition_spike")
        .build();
    let result = Rc::new(RefCell::new(None));
    let draw_count = Rc::new(Cell::new(0usize));
    let draw_errors = Rc::new(RefCell::new(Vec::new()));

    let result_on_activate = result.clone();
    let draw_count_on_activate = draw_count.clone();
    let draw_errors_on_activate = draw_errors.clone();
    app.connect_activate(move |app| {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Noctivue GTK4 composition spike")
            .default_width(360)
            .default_height(240)
            .build();
        let fixed = gtk4::Fixed::new();
        let area = gtk4::DrawingArea::new();
        area.set_widget_name("skia-custom-surface");
        area.set_content_width(280);
        area.set_content_height(160);
        area.set_size_request(280, 160);
        area.set_overflow(gtk4::Overflow::Hidden);
        area.set_can_target(true);
        area.set_accessible_role(gtk4::AccessibleRole::Img);
        area.update_property(&[gtk4::accessible::Property::Label("Skia custom surface")]);

        let button = gtk4::Button::with_label("Native GTK button");
        button.set_widget_name("native-button");
        button.set_size_request(220, 56);
        button.set_accessible_role(gtk4::AccessibleRole::Button);

        let draws = draw_count_on_activate.clone();
        let errors = draw_errors_on_activate.clone();
        let renderer = Rc::new(RefCell::new(SkiaRenderer::new()));
        let renderer_for_draw = renderer.clone();
        area.set_draw_func(move |_area, context, width, height| {
            if width <= 0 || height <= 0 {
                return;
            }
            let ops = [
                Op::FillRect((0, 0, i64::from(width), i64::from(height)), [36, 48, 64]),
                Op::FillRect(
                    (12, 12, i64::from(width / 3), i64::from(height / 2)),
                    [220, 42, 70],
                ),
            ];
            let painted = (|| {
                let mut renderer = renderer_for_draw.borrow_mut();
                renderer
                    .render_raster(
                        width as u32,
                        height as u32,
                        &ops,
                        1.0,
                        [36, 48, 64],
                        None,
                    )
                    .map_err(|error| format!("{error:?}"))?;
                let mut pixels = vec![0u32; width as usize * height as usize];
                renderer
                    .read_xrgb(&mut pixels)
                    .map_err(|error| format!("{error:?}"))?;
                let bytes = pixels
                    .into_iter()
                    .flat_map(u32::to_ne_bytes)
                    .collect::<Vec<_>>();
                let image = gtk4::cairo::ImageSurface::create_for_data(
                    bytes,
                    gtk4::cairo::Format::Rgb24,
                    width,
                    height,
                    width * 4,
                )
                .map_err(|error| error.to_string())?;
                context
                    .set_source_surface(&image, 0.0, 0.0)
                    .map_err(|error| error.to_string())?;
                context.paint().map_err(|error| error.to_string())
            })();
            if let Err(error) = painted {
                errors.borrow_mut().push(error);
            } else {
                draws.set(draws.get() + 1);
            }
        });

        fixed.put(&button, 35.0, 42.0);
        fixed.put(&area, 0.0, 0.0);
        window.set_child(Some(&fixed));
        window.present();

        let window_for_timeout = window.clone();
        let app_for_timeout = app.clone();
        let fixed_for_timeout = fixed.clone();
        let button_for_timeout = button.clone();
        let area_for_timeout = area.clone();
        let result_for_timeout = result_on_activate.clone();
        gtk4::glib::timeout_add_local_once(Duration::from_millis(700), move || {
            let hit_before_reorder = hit_target(
                &fixed_for_timeout,
                &button_for_timeout,
                &area_for_timeout,
                70.0,
                70.0,
            );
            area_for_timeout.insert_before(&fixed_for_timeout, Some(&button_for_timeout));
            fixed_for_timeout.queue_draw();
            let hit_after_reorder = hit_target(
                &fixed_for_timeout,
                &button_for_timeout,
                &area_for_timeout,
                70.0,
                70.0,
            );

            let transform = gtk4::gsk::Transform::new()
                .rotate(3.0)
                .translate(&gtk4::graphene::Point::new(1.0, 0.0));
            fixed_for_timeout.set_child_transform(&area_for_timeout, Some(&transform));
            let transformed = fixed_for_timeout
                .child_transform(&area_for_timeout)
                .is_some();

            let button_focused = button_for_timeout.grab_focus();
            let old_size = (area_for_timeout.width(), area_for_timeout.height());
            area_for_timeout.set_size_request(300, 170);
            fixed_for_timeout.move_(&area_for_timeout, 4.0, 2.0);
            fixed_for_timeout.queue_draw();
            let app_for_quit = app_for_timeout.clone();
            gtk4::glib::timeout_add_local_once(Duration::from_millis(250), move || {
                let surface_resized =
                    area_for_timeout.width() > old_size.0 && area_for_timeout.height() > old_size.1;
                let drawing_clipped = hit_target(
                    &fixed_for_timeout,
                    &button_for_timeout,
                    &area_for_timeout,
                    320.0,
                    180.0,
                ) != HitTarget::SkiaSurface;
                let scale_factor = window_for_timeout.scale_factor();
                *result_for_timeout.borrow_mut() = Some(ProbeResult {
                    hit_before_reorder,
                    hit_after_reorder,
                    button_focused,
                    surface_resized,
                    drawing_clipped,
                    transformed,
                    scale_factor,
                });
                println!("GTK4 composition spike ready for screenshot and AT-SPI inspection");
                println!(
                    "GTK scale factor: {scale_factor}; overlap hit: {hit_before_reorder:?} -> {hit_after_reorder:?}"
                );
                use std::io::Write;
                std::io::stdout()
                    .flush()
                    .expect("flush GTK4 readiness marker");
                gtk4::glib::timeout_add_local_once(Duration::from_secs(15), move || {
                    app_for_quit.quit()
                });
            });
        });
    });

    let _ = app.run_with_args(&["noctivue-gtk4-composition-spike"]);

    assert!(
        draw_count.get() > 0,
        "GTK must invoke the Skia drawing area"
    );
    assert!(
        draw_errors.borrow().is_empty(),
        "Skia-to-Cairo drawing failed: {:?}",
        draw_errors.borrow()
    );
    let result = result
        .borrow()
        .expect("GTK window timed out before collecting composition results");
    assert_ne!(
        result.hit_before_reorder, result.hit_after_reorder,
        "reordering siblings must change the overlapping hit target"
    );
    assert!(
        [result.hit_before_reorder, result.hit_after_reorder].contains(&HitTarget::NativeButton),
        "native GTK button must participate in overlap hit testing: {result:?}"
    );
    assert!(
        [result.hit_before_reorder, result.hit_after_reorder].contains(&HitTarget::SkiaSurface),
        "Skia surface must participate in overlap hit testing: {result:?}"
    );
    assert!(result.button_focused, "native GTK button must accept focus");
    assert!(result.surface_resized, "custom GTK surface must resize");
    assert!(
        result.drawing_clipped,
        "custom GTK drawing must respect its bounds"
    );
    assert!(
        result.transformed,
        "GTK must retain a non-identity child transform"
    );
    assert!(
        result.scale_factor >= 1,
        "GTK reported an invalid scale factor"
    );
}
