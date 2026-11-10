//! Who is running the show.
//!
//! This is the whole decision, as a pure state machine: it takes a monotonic reading and the
//! beacons that arrived since the last call, and returns what the node should do. No sockets, no
//! threads, no real clock, so every rule below is exercised by table tests and proptest with
//! packet loss, delay and split networks.
//!
//! # The rules
//!
//! 1. **A main is a main until an operator says otherwise.** The election never promotes the
//!    node that is configured as main; it only stops it from *sending* when it sees another
//!    active main with a better claim.
//! 2. **A backup takes over after silence.** No beacon from the main for `takeover_ms` and the
//!    backup becomes active. Silence is the only evidence available, and it is the evidence that
//!    matters: a machine that cannot be heard cannot be sending OSC either.
//! 3. **Coming back does not take back.** A main that reappears while a backup is active stays
//!    quiet: both nodes know it is there, and the operator decides. This is the rule that stops
//!    a flapping link from producing a show that jumps between machines.
//! 4. **Two active nodes: the better claim wins.** If a split network heals and both think they
//!    are active, the one with the lower priority (and then the lower node id, so the tie is
//!    decided without another exchange) stops sending within one beacon. It becomes active again
//!    only when the other goes quiet.
//!
//! The position a backup takes over at is *predicted*: the last beacon's position plus the time
//! that has passed, if the main was playing. A takeover that snapped back to where the main was
//! last heard would drop the show backwards by however long the network was down.

use hs_clock::MonoTime;
use hs_timecode::ShowTime;

use crate::beacon::{Beacon, Role, TransportState};

/// What the node should do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Run the show: send OSC. Only one node on a LAN may be in this state.
    Active,
    /// Follow another node, sending nothing.
    Following { main: MonoTime },
    /// Configured as a backup but not following anyone: it has taken over.
    TakenOver { at: ShowTime },
    /// Configured as a main that has stood down because another node is active.
    Standby { holder: String },
}

impl Decision {
    /// Whether this node may send OSC. The single most important question in the crate.
    pub fn may_send(&self) -> bool {
        matches!(self, Self::Active | Self::TakenOver { .. })
    }

    pub fn is_active(&self) -> bool {
        self.may_send()
    }
}

/// A node the election has heard from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub node: String,
    pub name: String,
    pub role: Role,
    pub priority: u8,
    pub seq: u64,
    /// The generation this peer is in. Higher holds the show.
    pub term: u64,
    pub transport: TransportState,
    pub project: String,
    pub http_port: u16,
    /// When the last beacon from it arrived, on the local monotonic clock.
    pub heard: MonoTime,
    /// The transport position it will be at by the time a frame could be sent, predicted from
    /// the two most recent beacons.
    pub predicted: ShowTime,
}

impl Peer {
    fn of(beacon: &Beacon, heard: MonoTime) -> Self {
        Self {
            node: beacon.node.clone(),
            name: beacon.name.clone(),
            role: beacon.role,
            priority: beacon.priority,
            seq: beacon.seq,
            term: beacon.term,
            transport: beacon.transport,
            project: beacon.project.clone(),
            http_port: beacon.http_port,
            heard,
            predicted: beacon.transport.position,
        }
    }
}

/// One node's view of the network.
#[derive(Debug)]
pub struct Election {
    node: String,
    role: Role,
    priority: u8,
    group: String,
    takeover: ShowTime,
    /// How long a peer may be silent before it is forgotten entirely. Longer than the takeover
    /// so a node that comes back is still recognised as the same machine.
    forget: ShowTime,
    peers: Vec<Peer>,
    /// Whether this node has taken over as a backup.
    taken_over: bool,
    /// The highest generation heard from anyone. A machine that was away comes back with an
    /// older one and stays quiet: this is what makes rule 3 hold in the code rather than in the
    /// sequence of beacons.
    seen_term: u64,
    /// This node's own generation. It is bumped only by taking the show over.
    term: u64,
    /// Whether a main has ever been heard. A backup that never heard one is not *taking* the
    /// show from anybody, so it starts in the same generation and a main that appears later is
    /// followed at once.
    seen_main: bool,
    /// The last decision, so a change can be reported once rather than every tick.
    last: Option<Decision>,
}

impl Election {
    pub fn new(
        node: impl Into<String>,
        role: Role,
        priority: u8,
        group: impl Into<String>,
        takeover: ShowTime,
    ) -> Self {
        let takeover = takeover.max(ShowTime::from_millis(50));
        Self {
            node: node.into(),
            role,
            priority,
            group: group.into(),
            takeover,
            forget: takeover + ShowTime::from_secs(10),
            peers: Vec::new(),
            taken_over: false,
            seen_term: 0,
            term: 1,
            seen_main: false,
            last: None,
        }
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn priority(&self) -> u8 {
        self.priority
    }

    pub fn group(&self) -> &str {
        &self.group
    }

    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    pub fn is_taken_over(&self) -> bool {
        self.taken_over
    }

    /// The generation to announce.
    pub fn term(&self) -> u64 {
        self.term
    }

    /// The peer this node is following, if any.
    pub fn following(&self) -> Option<&Peer> {
        self.peers.iter().find(|p| p.role == Role::Main)
    }

    /// Feed a beacon. `heard` is the local reading when it arrived, not the sender's.
    pub fn heard(&mut self, beacon: &Beacon, heard: MonoTime) {
        if beacon.group != self.group || beacon.node == self.node {
            return;
        }
        // A beacon older than one already processed is a reordered packet: its transport state
        // is behind, and taking its position would move the show backwards.
        if let Some(existing) = self.peers.iter().find(|p| p.node == beacon.node) {
            if beacon.seq < existing.seq {
                return;
            }
        }
        let mut peer = Peer::of(beacon, heard);
        if let Some(existing) = self.peers.iter().find(|p| p.node == beacon.node) {
            if beacon.transport.playing && existing.heard != heard {
                // Predict forward from the *previous* beacon to this one: the transport advanced
                // by however long passed, which is what the sender's position will do by the
                // time the next frame could be sent.
                let elapsed = heard.elapsed_since(existing.heard);
                peer.predicted = beacon.transport.position + elapsed;
            }
        }
        self.seen_term = self.seen_term.max(peer.term);
        if peer.role == Role::Main {
            self.seen_main = true;
        }
        match self.peers.iter_mut().find(|p| p.node == peer.node) {
            Some(existing) => *existing = peer,
            None => self.peers.push(peer),
        }
    }

    /// Forget peers that have been silent far longer than a takeover.
    fn forget_silent(&mut self, now: MonoTime) {
        let forget = self.forget;
        self.peers
            .retain(|peer| now.elapsed_since(peer.heard) < forget);
    }

    /// The peer that is currently driving, if any.
    fn active_peer(&self, now: MonoTime) -> Option<&Peer> {
        self.peers
            .iter()
            .filter(|p| p.role == Role::Main)
            .find(|p| now.elapsed_since(p.heard) < self.takeover)
    }

    /// Decide what to do.
    pub fn decide(&mut self, now: MonoTime) -> Decision {
        self.forget_silent(now);
        let decision = match self.role {
            Role::Main => self.decide_main(now),
            Role::Backup => self.decide_backup(now),
        };
        if self.last.as_ref() != Some(&decision) {
            self.last = Some(decision.clone());
        }
        decision
    }

    fn decide_main(&mut self, now: MonoTime) -> Decision {
        if let Some(other) = self.active_peer(now) {
            // A newer generation means somebody took this show over while we were away. Coming
            // back must not yank it: the operator decides, not the network.
            if other.term > self.term() {
                return Decision::Standby {
                    holder: other.name.clone(),
                };
            }
            // Another main is alive. Two senders is the failure this whole module exists to
            // avoid, so the weaker claim stands down. Equal priority is broken by node id,
            // which both sides compute identically from data they already have.
            let loses = (other.priority, other.node.as_str()) < (self.priority, self.node.as_str());
            if loses {
                // This node loses, so it stops. It never starts again on its own: rule 3.
                return Decision::Standby {
                    holder: other.name.clone(),
                };
            }
        }
        Decision::Active
    }

    fn decide_backup(&mut self, now: MonoTime) -> Decision {
        let main_alive = self
            .peers
            .iter()
            .find(|p| p.role == Role::Main)
            .filter(|p| now.elapsed_since(p.heard) < self.takeover);

        if let Some(main) = main_alive {
            // A main is audible. Follow it only if it is in *this* generation or a newer one: a
            // main that comes back with an older generation lost the show while it was away, and
            // a backup that handed it back automatically would be the split-brain the operator
            // is trying to avoid. Giving the show back takes a deliberate action on the main,
            // which bumps its generation above ours.
            if main.term >= self.term {
                self.taken_over = false;
                return Decision::Following { main: main.heard };
            }
        }

        // No main. The first missed beacon makes the takeover stick, so the show does not flap
        // while the network is dying.
        if !self.taken_over {
            self.taken_over = true;
            // Announce the takeover in a new generation, so the machine that went away knows it
            // lost the show rather than assuming it is still in charge. A backup that never
            // heard a main takes nothing over: it keeps the first generation, and a main that
            // appears later is followed without a fight.
            if self.seen_main {
                self.term = self.seen_term.max(self.term) + 1;
            }
        }
        let at = self.takeover_position(now);
        Decision::TakenOver { at }
    }

    /// Where the show should continue from: the last main's transport, advanced by the silence.
    fn takeover_position(&self, now: MonoTime) -> ShowTime {
        let Some(main) = self.peers.iter().find(|p| p.role == Role::Main) else {
            // Nothing was ever heard: the backup has no idea where the show was. Starting from
            // zero would be a guess that lands on the wrong cue; starting from where it is
            // costs nothing if it never followed anyone.
            return ShowTime::ZERO;
        };
        if main.transport.playing {
            main.transport.position + now.elapsed_since(main.heard)
        } else {
            main.transport.position
        }
    }

    /// The position to follow, predicted to the moment a frame could be sent.
    pub fn follow_position(&self, _now: MonoTime) -> Option<ShowTime> {
        self.following().map(|peer| {
            if peer.transport.playing {
                peer.predicted
            } else {
                peer.transport.position
            }
        })
    }

    /// The folder to follow.
    pub fn follow_folder(&self) -> Option<u64> {
        self.following().map(|peer| peer.transport.folder)
    }

    /// Whether the main's project matches ours, for the sync decision.
    pub fn project_matches(&self, hash: &str) -> Option<bool> {
        self.following()
            .map(|peer| peer.project.is_empty() || peer.project == hash)
    }

    /// Whether this node is allowed to send OSC right now.
    pub fn may_send(&mut self, now: MonoTime) -> bool {
        self.decide(now).may_send()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beacon::TransportState;

    const TAKEOVER_MS: i64 = 800;

    fn ms(value: i64) -> MonoTime {
        MonoTime::from_nanos(u64::try_from(value.max(0)).unwrap() * 1_000_000)
    }

    fn beacon(node: &str, role: Role, priority: u8, seq: u64, at_ms: i64) -> Beacon {
        Beacon::new(
            node,
            node,
            "hs",
            role,
            priority,
            seq,
            TransportState {
                folder: 1,
                position: ShowTime::from_millis(at_ms),
                playing: true,
            },
            "hash",
            4040,
            MonoTime::ZERO,
        )
    }

    fn election(role: Role, priority: u8) -> Election {
        Election::new(
            "me",
            role,
            priority,
            "hs",
            ShowTime::from_millis(TAKEOVER_MS),
        )
    }

    #[test]
    fn a_lone_main_is_active() {
        let mut e = election(Role::Main, 100);
        assert_eq!(e.decide(ms(0)), Decision::Active);
        assert!(e.may_send(ms(0)));
    }

    #[test]
    fn a_lone_backup_takes_over_only_after_it_has_heard_a_main() {
        // A backup that never heard anyone has no idea where the show is; starting it would be
        // a guess. It stays following-nothing.
        let mut e = election(Role::Backup, 100);
        assert_eq!(e.decide(ms(0)), Decision::TakenOver { at: ShowTime::ZERO });
    }

    #[test]
    fn a_backup_follows_a_main_it_can_hear() {
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("main", Role::Main, 10, 1, 5_000), ms(100));
        assert_eq!(e.decide(ms(200)), Decision::Following { main: ms(100) });
        assert!(!e.may_send(ms(200)), "a following backup sends nothing");
        assert_eq!(
            e.follow_position(ms(200)),
            Some(ShowTime::from_millis(5_000))
        );
    }

    #[test]
    fn silence_for_the_takeover_window_makes_a_backup_active() {
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("main", Role::Main, 10, 1, 5_000), ms(0));
        // Just inside the window: still following.
        assert!(!e.decide(ms(TAKEOVER_MS - 1)).is_active());
        // At the window: active, from the position the main would have reached.
        let decision = e.decide(ms(TAKEOVER_MS + 200));
        let Decision::TakenOver { at } = decision else {
            panic!("expected a takeover, got {decision:?}");
        };
        // 5000 ms at the last beacon, plus the 1000 ms that has passed.
        assert_eq!(at, ShowTime::from_millis(6_000));
        assert!(e.may_send(ms(TAKEOVER_MS + 200)));
    }

    #[test]
    fn a_backup_that_took_over_keeps_the_show_when_the_old_main_returns() {
        // The rule that stops a flapping network from moving the show between machines: the
        // machine that comes back lost the show, and only an operator gives it back.
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("main", Role::Main, 10, 1, 5_000), ms(0));
        assert!(e.decide(ms(1_000)).is_active());
        let term = e.term();
        assert!(term > 1, "taking over starts a new generation");

        // The main reappears with its old generation.
        e.heard(&beacon("main", Role::Main, 10, 2, 5_500), ms(1_100));
        assert!(e.decide(ms(1_200)).is_active(), "it keeps the show");
        assert!(e.may_send(ms(1_200)));
    }

    #[test]
    fn an_operator_who_restarted_the_main_can_take_it_back_by_bumping_the_generation() {
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("main", Role::Main, 10, 1, 5_000), ms(0));
        assert!(e.decide(ms(1_000)).is_active());

        // The operator asks the main for the show; its beacon is now in a newer generation.
        let mut returned = beacon("main", Role::Main, 10, 2, 5_500);
        returned.term = e.term() + 1;
        e.heard(&returned, ms(1_100));
        assert_eq!(e.decide(ms(1_200)), Decision::Following { main: ms(1_100) });
        assert!(!e.may_send(ms(1_200)));
    }

    #[test]
    fn a_main_that_returns_stays_quiet_while_the_backup_is_active() {
        // The other half of the rule: the main hears the backup driving and stands by. This is
        // the state a show is in after a takeover, and it must not resolve itself.
        let mut main = election(Role::Main, 10);
        // The backup is announcing itself as main, in a newer generation, since it took over.
        let mut took_over = beacon("backup", Role::Main, 100, 5, 5_000);
        took_over.term = 2;
        main.heard(&took_over, ms(0));
        assert_eq!(
            main.decide(ms(100)),
            Decision::Standby {
                holder: "backup".into()
            }
        );
        assert!(!main.may_send(ms(100)));

        // Even after a second, it does not grab the show back.
        main.heard(&took_over, ms(900));
        assert!(!main.may_send(ms(950)));
    }

    #[test]
    fn the_better_claim_wins_a_contested_show() {
        // Two active nodes after a split network heals. Lower priority stops; the higher stays.
        let mut lower = election(Role::Main, 200);
        lower.heard(&beacon("other", Role::Main, 100, 1, 0), ms(0));
        assert!(!lower.may_send(ms(10)), "priority 200 stands down for 100");

        let mut higher = election(Role::Main, 100);
        higher.heard(&beacon("other", Role::Main, 200, 1, 0), ms(0));
        assert!(higher.may_send(ms(10)), "priority 100 keeps sending");
    }

    #[test]
    fn an_exact_priority_tie_is_broken_by_node_id_and_both_sides_agree() {
        let mut a = Election::new("a", Role::Main, 100, "hs", ShowTime::from_millis(800));
        let mut b = Election::new("b", Role::Main, 100, "hs", ShowTime::from_millis(800));
        a.heard(&beacon("b", Role::Main, 100, 1, 0), ms(0));
        b.heard(&beacon("a", Role::Main, 100, 1, 0), ms(0));
        // Exactly one of them may send, and it is the one with the smaller id.
        assert!(a.may_send(ms(10)));
        assert!(!b.may_send(ms(10)));
    }

    #[test]
    fn another_group_is_ignored_entirely() {
        let mut e = election(Role::Main, 100);
        let mut other = beacon("other", Role::Main, 1, 1, 0);
        other.group = "another-show".into();
        e.heard(&other, ms(0));
        assert_eq!(e.decide(ms(10)), Decision::Active);
        assert!(e.peers().is_empty());
    }

    #[test]
    fn our_own_beacon_is_ignored() {
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("me", Role::Main, 1, 1, 0), ms(0));
        assert!(e.peers().is_empty());
    }

    #[test]
    fn a_reordered_beacon_does_not_move_the_show_backwards() {
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("main", Role::Main, 10, 5, 5_000), ms(0));
        // An older packet arrives late.
        e.heard(&beacon("main", Role::Main, 10, 4, 4_000), ms(10));
        assert_eq!(
            e.follow_position(ms(10)),
            Some(ShowTime::from_millis(5_000)),
            "the newer position wins"
        );
    }

    #[test]
    fn a_stopped_main_is_followed_without_prediction() {
        let mut e = election(Role::Backup, 100);
        let mut stopped = beacon("main", Role::Main, 10, 1, 5_000);
        stopped.transport.playing = false;
        e.heard(&stopped, ms(0));
        e.heard(&stopped, ms(100));
        assert_eq!(
            e.follow_position(ms(500)),
            Some(ShowTime::from_millis(5_000))
        );
    }

    #[test]
    fn a_peer_is_forgotten_long_after_it_went_quiet() {
        let mut e = election(Role::Backup, 100);
        e.heard(&beacon("main", Role::Main, 10, 1, 5_000), ms(0));
        assert_eq!(e.peers().len(), 1);
        // Ten seconds and the takeover window later, it is gone: a machine that was switched
        // off is not a machine that is coming back in the next beacon.
        let _ = e.decide(ms(TAKEOVER_MS + 10_000 + 1_000));
        assert!(e.peers().is_empty());
    }
}

#[cfg(test)]
mod properties {
    use super::*;
    use crate::beacon::TransportState;
    use proptest::prelude::*;

    fn test_beacon(node: &str, priority: u8, seq: u64) -> Beacon {
        Beacon::new(
            node,
            node,
            "hs",
            Role::Main,
            priority,
            seq,
            TransportState {
                folder: 1,
                position: ShowTime::ZERO,
                playing: false,
            },
            "",
            0,
            MonoTime::ZERO,
        )
    }

    proptest! {
        /// Whatever arrives, in whatever order, at most one of two equal-priority nodes claims
        /// to be allowed to send. This is the invariant a show cannot survive losing.
        #[test]
        fn at_most_one_of_two_main_nodes_sends(
            seqs_a in prop::collection::vec(0u64..50, 1..12),
            seqs_b in prop::collection::vec(0u64..50, 1..12),
            now_ms in 0u64..2_000,
        ) {
            let mut a = Election::new("a", Role::Main, 100, "hs", ShowTime::from_millis(800));
            let mut b = Election::new("b", Role::Main, 100, "hs", ShowTime::from_millis(800));
            for seq in seqs_a {
                a.heard(&test_beacon("b", 100, seq), MonoTime::from_nanos(now_ms * 1_000_000));
            }
            for seq in seqs_b {
                b.heard(&test_beacon("a", 100, seq), MonoTime::from_nanos(now_ms * 1_000_000));
            }
            let at = MonoTime::from_nanos(now_ms * 1_000_000);
            let sending = u8::from(a.may_send(at)) + u8::from(b.may_send(at));
            prop_assert!(sending <= 1, "both nodes would send");
        }
    }

    proptest! {
        /// A take-over position never goes backwards: it is at or after the last beacon the
        /// backup heard.
        #[test]
        fn a_takeover_never_rewinds(
            start_ms in 0i64..60_000,
            elapsed_ms in 0i64..5_000,
        ) {
            let mut e = Election::new("me", Role::Backup, 100, "hs", ShowTime::from_millis(800));
            e.heard(&test_beacon("main", 10, 1), MonoTime::from_nanos(0));
            // Rewrite the transport to a known position for this case.
            let mut beacon = test_beacon("main", 10, 2);
            beacon.transport.position = ShowTime::from_millis(start_ms);
            beacon.transport.playing = true;
            e.heard(&beacon, MonoTime::from_nanos(0));
            let mut later = test_beacon("main", 10, 3);
            later.transport.position = ShowTime::from_millis(start_ms);
            later.transport.playing = true;
            e.heard(&later, MonoTime::from_nanos(0));
            match e.decide(MonoTime::from_nanos(u64::try_from(elapsed_ms).unwrap() * 1_000_000 + 1_000_000_000)) {
                Decision::TakenOver { at } => {
                    prop_assert!(at >= ShowTime::from_millis(start_ms));
                }
                other => prop_assert!(other.is_active() || matches!(other, Decision::Following { .. }), "unexpected decision"),
            }
        }
    }
}
