pub use super::shell::error;
use super::{
    Request,
    shell::{Model, TICK},
};
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, io, rc::Rc};

slint::include_modules!();

fn render(ui: &Diagnostics, m: &Model) {
    ui.set_source(m.source.as_str().into());
    ui.set_file(m.file.as_str().into());
    ui.set_status(m.status.as_str().into());
    ui.set_details(m.details.as_str().into());
    ui.set_rows(m.details.lines().count() as i32);
    ui.set_busy(m.busy());
}

fn update(ui: &Diagnostics, m: &Rc<RefCell<Model>>, timer: &Rc<Timer>) {
    render(ui, &m.borrow());
    if !m.borrow().busy() {
        return;
    }
    let weak = ui.as_weak();
    let stop = Rc::downgrade(timer);
    let state = m.clone();
    timer.start(TimerMode::Repeated, TICK, move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut m = state.borrow_mut();
        if m.poll() {
            render(&ui, &m);
        }
        if !m.busy()
            && let Some(t) = stop.upgrade()
        {
            t.stop();
        }
    });
}

pub fn run(job: Request) -> io::Result<()> {
    let ui = Diagnostics::new().map_err(io::Error::other)?;
    let model = Rc::new(RefCell::new(Model::new(job)));
    let timer = Rc::new(Timer::default());
    update(&ui, &model, &timer);
    let weak = ui.as_weak();
    ui.on_choose(move || {
        if let Some(ui) = weak.upgrade() {
            model.borrow_mut().choose();
            update(&ui, &model, &timer);
        }
    });
    ui.on_dismiss(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run().map_err(io::Error::other)
}
