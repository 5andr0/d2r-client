//! npc on the installed bank: the row classes of the NPC voice channel and the gate on the voice start path.
use super::npc_speech::{dialog_line, set_npc_speech, DialogLine, NpcSpeech};
use super::monster_tests::serial;
use super::*;

#[test]
fn npc_installed_rows_and_start_gate() {
    let _g = serial();
    d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
    let wav = std::env::temp_dir().join("sound-npc.wav").display().to_string();
    let mut a = Audio::open(Kind::Capture(wav)).unwrap_or_else(|e| panic!("open: {e}"));

    // SOURCE sounds.txt (installed): NPC channel rows by class.
    let mut n = [0usize; 3];
    for r in a.bank.rows.iter().filter(|r| r.channel == "vo/eax/dialog_hd") {
        match dialog_line(&r.sound, &r.channel) {
            DialogLine::Conversation => n[0] += 1,
            DialogLine::Greeting => n[1] += 1,
            DialogLine::Bark => n[2] += 1,
            DialogLine::Other => unreachable!(),
        }
    }
    println!("npc vo/eax/dialog_hd rows: conversation {} greeting {} bark {}", n[0], n[1], n[2]);
    // audio-followups 2026-12-11: the installed sounds.txt (content key fc8f6f2d694202e150afb48fb1695e57) gives
    // 873 / 223 / 54 under this classifier, recounted from the table outside the crate; the viewer's copy expected
    // 874 / 223 / 53 (same 1150 rows, same classifier: one row moved class between the table it was written
    // against and the installed one). The barks are the rows without `_greeting` and `_act<digit>_`.
    assert_eq!(n.iter().sum::<usize>(), 1150, "installed NPC channel rows");
    assert_eq!(n, [873, 223, 54], "installed NPC channel classes (1150 rows)");
    let hero = a.bank.rows.iter().filter(|r| r.channel.starts_with("vo/eax/player-dialog")).count();
    assert!(hero > 0 && a.bank.rows.iter().filter(|r| r.channel.starts_with("vo/eax/player-dialog")).all(|r| dialog_line(&r.sound, &r.channel) == DialogLine::Other));

    // Text Only: a conversation line does not start (one console line); a greeting is not gated.
    set_npc_speech(NpcSpeech::TextOnly);
    a.said.remove("npc");
    assert_eq!(a.play("npc conversation", "warriv_act1_gossip_1"), None);
    assert!(a.said.contains("npc"), "Text Only refuses the conversation line");
    a.said.remove("npc");
    let _ = a.play("npc greeting", "akara_greeting_1");
    assert!(!a.said.contains("npc"), "greetings are not gated");
    // Audio and Text / Audio Only: the conversation line passes the gate.
    for m in [NpcSpeech::AudioAndText, NpcSpeech::AudioOnly] {
        set_npc_speech(m);
        let _ = a.play("npc conversation", "warriv_act1_gossip_2");
        assert!(!a.said.contains("npc"), "{m:?} keeps the voice");
    }
    // npc130: a manual audition (Bestiary Sounds pick = ui sound, Menu scope) is not gated by Text Only.
    set_npc_speech(NpcSpeech::TextOnly);
    a.said.remove("npc");
    a.scope = VoiceScope::Menu;
    let _ = a.play("npc130 audition", "warriv_act1_gossip_3");
    a.scope = VoiceScope::Gameplay;
    assert!(!a.said.contains("npc"), "the Bestiary audition plays under Text Only");
    set_npc_speech(NpcSpeech::AudioAndText);
}
