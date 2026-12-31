//! The card without its surface: nothing here takes the keyboard. The keys
//! are pressed in nix/password-test.nix.

use super::*;

fn field(label: &str, secret: bool, least: usize) -> Field {
    Field {
        key: label.to_lowercase(),
        label: label.into(),
        secret,
        least,
    }
}

fn question(fields: Vec<Field>, again: bool, can_remember: bool) -> Request {
    Request {
        id: 1,
        title: "Password for Example Office".into(),
        message: "This OpenVPN connection asks for a password.".into(),
        fields,
        again,
        can_remember,
        everyone: again,
        expected: false,
    }
}

type Said = Rc<RefCell<Vec<(Vec<String>, bool)>>>;

fn listening() -> (Said, Callbacks) {
    let said = Said::default();
    let to = said.clone();
    let callbacks = Callbacks {
        on_answer: Rc::new(move |a| to.borrow_mut().push((a.values, a.remember))),
        on_cancel: Rc::new(|_| panic!("nobody cancelled")),
    };
    (said, callbacks)
}

fn caption(card: &NetworkCard) -> String {
    card.caption.widget().text().to_string()
}

fn type_in(card: &NetworkCard, at: usize, text: &str) {
    card.inputs.borrow()[at].entry.set_text(text);
}

#[test]
fn the_card_has_a_field_for_each_thing_and_a_name_for_each_control() {
    posture_ui::gtk_test::run("the network card", || {
        let app = gtk4::Application::builder()
            .application_id("dev.posture.test.network")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let card = NetworkCard::new(&app);

        // One password, too short at first.
        let (said, callbacks) = listening();
        card.fill(
            &question(vec![field("Password", true, 8)], false, true),
            callbacks,
        );
        assert_eq!(ui::a11y::nameless(&card.card), Vec::<String>::new());
        // The field, Remember, Cancel, Connect.
        assert_eq!(ui::a11y::controls(&card.card).len(), 4);
        assert_eq!(caption(&card), "Enter it to connect");
        card.answer();
        assert_eq!(caption(&card), "Enter the password");
        type_in(&card, 0, "hunter2");
        card.answer();
        assert_eq!(caption(&card), "The password has at least 8 characters");
        assert!(said.borrow().is_empty());
        type_in(&card, 0, "hunter22");
        assert_eq!(caption(&card), "Enter it to connect");
        card.remember.set_active(true);
        card.answer();
        // One answer for one question.
        card.answer();
        card.hide();
        assert_eq!(*said.borrow(), [(vec!["hunter22".to_string()], true)]);

        // The next one has nothing of it, and says that it was wrong.
        let (said, callbacks) = listening();
        let fields = vec![field("Answer", false, 1), field("Password", true, 1)];
        card.fill(&question(fields, true, false), callbacks);
        assert_eq!(caption(&card), "That was not right");
        assert!(!card.remember_row.is_visible() && !card.remember.is_active());
        assert_eq!(ui::a11y::nameless(&card.card), Vec::<String>::new());
        assert_eq!(card.inputs.borrow().len(), 2);
        assert_eq!(card.inputs.borrow()[1].entry.text(), "");
        assert!(card.remember_hint.label().contains("everybody"));
        type_in(&card, 0, "314159");
        type_in(&card, 1, "hunter22");
        card.answer();
        let both = vec!["314159".to_string(), "hunter22".to_string()];
        assert_eq!(*said.borrow(), [(both, false)]);
    });
}

#[test]
fn what_is_typed_when_a_card_comes_by_itself_goes_nowhere() {
    let start = Instant::now();
    let after = |ms| start + std::time::Duration::from_millis(ms);
    let pause = Pause {
        since: Cell::new(start),
        over: Cell::new(true),
    };
    pause.begin(start, false);
    // In the middle of a sentence, also when that takes longer than a second.
    for ms in [100, 700, 1300, 2000, 2900] {
        assert!(!pause.takes(after(ms)), "{ms}");
    }
    // Then they stopped, saw it, and type the password.
    assert!(pause.takes(after(3900)) && pause.takes(after(3950)));

    // The card that somebody just asked for is ready at once.
    pause.begin(start, true);
    assert!(pause.takes(start));
}
