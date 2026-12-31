"""Tests of the update service of the Aura image and of the server for local builds. They need no
device: RAUC, the start-up scripts and the bridge are fakes, and time is a counter."""

import hashlib
import json
import socket
import struct
import threading
import types
import urllib.error
import urllib.request
from collections.abc import Callable, Iterator
from importlib.machinery import SourceFileLoader
from pathlib import Path

import pytest
import serve_updates

OVERLAY = Path(__file__).resolve().parents[2] / "images/luckfox-aura/overlay"
OLD = ("0.1.0+gaaaaaaa", "20261229T100000Z")
NEW = ("0.1.0+gbbbbbbb", "20261229T110000Z")
DATA = b"the bundle"


class Restarted(Exception):
    pass


class Rauc:
    """Records each program that the service runs."""

    def __init__(self) -> None:
        self.calls: list[str] = []
        self.signed, self.info_code, self.install_code = NEW, 0, 0

    def __call__(self, *command: str, timeout: int = 60) -> tuple[int, str]:
        words = [Path(command[0]).name, *command[1:]]
        self.calls.append(" ".join(w for w in words if "bundle.raucb" not in w))
        if "info" in command:
            version, build = self.signed
            return self.info_code, f"RAUC_MF_VERSION='{version}'\nRAUC_MF_BUILD='{build}'\n"
        return (self.install_code if "install" in command else 0), ""


class FakeBridge:
    def __init__(self) -> None:
        self.works = True
        self.channels: list[int] = [0, 1]
        self.receiver = False
        self.sent = False

    def controlled(self) -> bool:
        return self.works and self.receiver

    def sent_frames(self, channels: list[int]) -> bool:
        return self.sent

    def cameras(self) -> list[int]:
        self.take()
        return self.channels

    def take(self) -> None:
        if not self.works:
            raise TimeoutError
        if self.receiver:
            raise self.busy


@pytest.fixture
def up(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> types.ModuleType:
    """The service, with its files in a temporary folder and with fakes around it."""
    monkeypatch.setenv("SKELLYVISION_ROOT", str(tmp_path))
    loader = SourceFileLoader("skellyvision_update", str(OVERLAY / "usr/bin/skellyvision-update"))
    module = types.ModuleType(loader.name)
    exec(loader.get_code(loader.name), module.__dict__)  # Makes no cache file in the overlay.
    for folder in ("etc", "run", "userdata/update"):
        (tmp_path / folder).mkdir(parents=True)
    module.RELEASE.write_text("\n".join(OLD) + "\n")
    module.rauc = module.call = Rauc()
    module.bridge = FakeBridge()
    module.bridge.busy = module.Busy
    module.Bridge = lambda: module.bridge
    module.now = 0.0
    module.on_sleep = lambda: None

    def sleep(seconds: float) -> None:
        module.now += seconds
        module.on_sleep()

    def restart() -> None:
        raise Restarted

    module.time = types.SimpleNamespace(monotonic=lambda: module.now, sleep=sleep)
    module.restart = restart
    module.offer = NEW
    module.source_answers = True

    def look() -> tuple:
        if not module.source_answers:
            raise OSError("no answer")
        return "http://source", module.offer, "", len(DATA)

    def download(*_: object) -> None:
        module.BUNDLE.write_bytes(DATA)

    module.real_look, module.real_download = module.look, module.download
    module.look, module.download = look, download
    module.real_refill, module.refill = module.refill, lambda: None
    return module


def _run_until(up: types.ModuleType, seconds: float, each: Callable[[], None] = lambda: None) -> None:
    """Run the service until a time. The test fails when the service ends in another way."""

    class Enough(Exception):
        pass

    def on_sleep() -> None:
        each()
        if up.now >= seconds:
            raise Enough

    up.on_sleep = on_sleep
    with pytest.raises(Enough):
        up.run()


def _trial(up: types.ModuleType, **values: object) -> None:
    trial = {"update": NEW, "bridge": True, "cameras": [0, 1], "installed": True, **values}
    up.TRIAL.write_text(json.dumps(trial))


# Which update is newer


def test_the_version_number_wins_and_then_the_build_time(up: types.ModuleType) -> None:
    sequence = [
        ("0.1.0-alpha.2", "20270101T000000Z"),
        ("0.1.0-beta.1", ""),
        ("0.1.0-rc.9", ""),
        ("0.1.0-rc.10", ""),
        ("0.1.0+gfffffff", "20260101T000000Z"),
        ("0.1.0+gaaaaaaa.dirty", "20260102T000000Z"),
        ("0.2.0", "20250101T000000Z"),
        ("0.10.0", "20250101T000000Z"),
    ]
    assert sorted(reversed(sequence), key=up.order) == sequence


@pytest.mark.parametrize("update", [("latest", ""), ("0.1.0", "today"), ("0.1.0\n9", "")])
def test_a_bad_version_is_refused(up: types.ModuleType, update: tuple[str, str]) -> None:
    with pytest.raises(ValueError, match="bad version"):
        up.order(update)


# When it looks and installs


def test_an_update_waits_for_30_minutes_with_no_receiver(up: types.ModuleType) -> None:
    def each() -> None:
        up.bridge.receiver = 1000 < up.now < 2000

    _run_until(up, 3700, each)
    assert up.BUNDLE.exists() and "rauc install" not in up.rauc.calls
    up.rauc.calls.clear()
    up.now, up.on_sleep = 0.0, each
    with pytest.raises(Restarted):
        up.run()
    assert 3790 <= up.now <= 3810
    assert up.rauc.calls == ["rauc info --output-format=shell", "S60gige-bridge stop", "rauc install"]
    trial = json.loads(up.TRIAL.read_text())
    assert trial == {"update": [*NEW], "bridge": True, "cameras": [0, 1], "installed": True}


def test_a_receiver_at_the_last_moment_stops_the_install(up: types.ModuleType) -> None:
    up.bridge.receiver = True
    with pytest.raises(up.Busy):
        up.install(NEW, up.bridge)
    assert up.rauc.calls == [] and not up.TRIAL.exists()


@pytest.mark.parametrize("offer", [OLD, ("0.0.9", "20270101T000000Z")])
def test_an_older_or_equal_build_is_not_installed(
    up: types.ModuleType, offer: tuple[str, str]
) -> None:
    up.offer = offer
    _run_until(up, 90000)
    assert up.rauc.calls == []


def test_automatic_updates_can_be_off_and_now_works_at_once(up: types.ModuleType) -> None:
    up.OFF.touch()
    _run_until(up, 90000)
    assert up.rauc.calls == []
    up.now, up.on_sleep = 0.0, lambda: up.main(["now"])
    with pytest.raises(Restarted):
        up.run()
    assert up.now <= 20


def test_now_does_not_interrupt_a_receiver(up: types.ModuleType) -> None:
    up.bridge.receiver = True
    _run_until(up, 5000, lambda: up.NOW.touch())
    assert up.rauc.calls == []
    assert "receiver has control" in up.read(up.STATE)


def test_a_source_that_does_not_answer_is_asked_each_hour(up: types.ModuleType) -> None:
    up.source_answers = False
    looks = []
    look = up.look
    up.look = lambda: looks.append(up.now) or look()
    _run_until(up, 8000)
    assert looks == [600, 4200, 7800]


# Failures


@pytest.mark.parametrize("failure", ["signature", "label", "install"])
def test_a_failed_build_is_not_tried_again(up: types.ModuleType, failure: str) -> None:
    if failure == "signature":
        up.rauc.info_code = 1
    elif failure == "label":
        up.rauc.signed = OLD  # An old bundle with the name of a new one.
    else:
        up.rauc.install_code = 1
    _run_until(up, 200000)
    tried = "rauc install" if failure == "install" else "rauc info --output-format=shell"
    assert up.rauc.calls.count(tried) == 1
    assert ("rauc install" in up.rauc.calls) == (failure == "install")
    if failure == "install":
        assert up.rauc.calls[-1] == "S60gige-bridge start"
    assert up.FAILED.read_text() == " ".join(NEW) + "\n"
    assert "failed" in up.FAILURE.read_text()
    assert not up.TRIAL.exists() and not up.BUNDLE.exists()


# The trial


def test_a_version_that_works_is_marked_good_when_the_source_answers(up: types.ModuleType) -> None:
    _trial(up)
    up.RELEASE.write_text("\n".join(NEW) + "\n")
    up.FAILURE.write_text("an old failure")
    up.source_answers = False
    _run_until(up, 5000)
    assert up.STARTED.exists() and up.TRIAL.exists() and up.rauc.calls == []
    up.source_answers = True
    up.now, up.on_sleep = 0.0, lambda: None
    up.settle_trial(up.bridge)
    assert up.rauc.calls == ["rauc status mark-good booted"]
    assert not up.TRIAL.exists() and not up.FAILURE.exists()


@pytest.mark.parametrize("broken", ["bridge", "camera"])
def test_a_version_that_does_not_work_goes_back(up: types.ModuleType, broken: str) -> None:
    _trial(up)
    up.RELEASE.write_text("\n".join(NEW) + "\n")
    up.bridge.works = broken != "bridge"
    up.bridge.channels = [0]
    with pytest.raises(Restarted):
        up.run()
    assert 300 <= up.now <= 320 and not up.STARTED.exists()
    assert up.rauc.calls == ["rauc status mark-bad booted"]

    # The old version starts. The source still has the failed build.
    up.RELEASE.write_text("\n".join(OLD) + "\n")
    up.rauc.calls.clear()
    up.bridge.works, up.now = True, 0.0
    _run_until(up, 200000)
    assert up.rauc.calls == ["rauc status mark-good booted"]
    assert "cameras did not send frames" in up.FAILURE.read_text()
    assert not up.TRIAL.exists() and up.STARTED.exists()


def test_a_power_loss_in_an_install_is_not_a_failure(up: types.ModuleType) -> None:
    _trial(up, installed=False)
    up.settle_trial(up.bridge)
    assert not up.TRIAL.exists() and not up.FAILED.exists()


def test_a_return_by_u_boot_is_a_failure(up: types.ModuleType) -> None:
    _trial(up)
    up.settle_trial(up.bridge)
    assert "did not complete its start-up" in up.FAILURE.read_text()


def test_a_receiver_in_the_trial_is_not_interrupted(up: types.ModuleType) -> None:
    _trial(up)
    up.RELEASE.write_text("\n".join(NEW) + "\n")
    up.bridge.receiver = True
    _run_until(up, 5000)
    # The watchdog must not reset a board that streams.
    assert up.STARTED.exists() and up.rauc.calls == []
    up.bridge.sent = True
    up.on_sleep = lambda: None
    up.settle_trial(up.bridge)
    assert up.rauc.calls == ["rauc status mark-good booted"]


def test_a_bridge_that_did_not_work_before_does_not_stop_an_update(up: types.ModuleType) -> None:
    up.bridge.works = False
    with pytest.raises(Restarted):
        up.install(NEW, up.bridge)
    up.RELEASE.write_text("\n".join(NEW) + "\n")
    up.settle_trial(up.bridge)
    assert up.rauc.calls[-1] == "rauc status mark-good booted"


# The other slot


class AbState:
    """The A/B state of U-Boot: the priority and the state of each slot."""

    def __init__(self, module: types.ModuleType, running: str, **states: str) -> None:
        self.running, self.primary, self.states = running, running, states
        self.partitions = module.PARTITIONS
        self.partitions.mkdir(parents=True)
        squashfs = b"hsqs" + bytes(36) + struct.pack("<Q", 5000) + b"r" * 5000
        for slot in "ab":
            good = slot == running.lower()
            (self.partitions / f"boot_{slot}").write_bytes((b"k" if good else b"x") * 9000)
            (self.partitions / f"system_{slot}").write_bytes(
                squashfs.ljust(20000, b"\0") if good else b"x" * 20000
            )

    def __call__(self, program: str, command: str, slot: str = "", state: str = "") -> tuple:
        assert Path(program).name == "rockchip-ab"
        if command == "get-current":
            return 0, f"{self.running}\n"
        if command == "get-primary":
            return 0, f"a warning\n{self.primary}\n"
        if command == "get-state":
            return 0, f"{self.states[slot]}\n"
        if command == "set-primary":
            self.primary, self.states[slot] = slot, "bad"
        else:
            self.states[slot] = state
        return 0, ""


@pytest.mark.parametrize(("running", "other"), ["AB", "BA"])
def test_a_slot_with_no_good_version_gets_the_running_one(
    up: types.ModuleType, running: str, other: str
) -> None:
    up.call = ab = AbState(up, running, **{running: "good", other: "bad"})
    up.real_refill()
    old, new = (ab.partitions / f"system_{slot.lower()}" for slot in (running, other))
    # The size in the squashfs header is 5000 bytes, thus two blocks of 4096.
    assert new.read_bytes() == old.read_bytes()[:8192] + b"x" * (20000 - 8192)
    boot = [(ab.partitions / f"boot_{slot}").read_bytes() for slot in "ab"]
    assert boot[0][:9000] == boot[1][:9000] == b"k" * 9000
    assert ab.primary == running and ab.states == {"A": "good", "B": "good"}


@pytest.mark.parametrize(("primary", "state"), [("A", "good"), ("B", "bad")])
def test_a_good_slot_and_a_manual_install_stay(
    up: types.ModuleType, primary: str, state: str
) -> None:
    up.call = ab = AbState(up, "A", A="good", B=state)
    ab.primary = primary
    up.real_refill()
    assert (ab.partitions / "boot_b").read_bytes() == b"x" * 9000 and ab.states["B"] == state


def test_a_copy_that_is_not_equal_is_not_marked_good(
    up: types.ModuleType, monkeypatch: pytest.MonkeyPatch
) -> None:
    up.call = ab = AbState(up, "A", A="good", B="bad")

    def fsync(_: int) -> None:  # The memory chip changes a byte.
        with (ab.partitions / "boot_b").open("r+b") as file:
            file.write(b"!")

    monkeypatch.setattr(up.os, "fsync", fsync)
    with pytest.raises(OSError, match="not equal"):
        up.real_refill()
    assert ab.states["B"] == "bad" and ab.primary == "A"


def test_the_copy_waits_for_a_receiver_and_an_error_does_not_stop_the_service(
    up: types.ModuleType,
) -> None:
    copies = []

    def refill() -> None:
        copies.append(up.now)
        raise OSError("no such slot")

    def each() -> None:
        up.bridge.receiver = up.now < 500

    up.refill, up.offer, up.bridge.receiver = refill, OLD, True
    _run_until(up, 90000, each)
    assert copies == [500]


# The network: servers of this test only, on ports of the system


@pytest.fixture
def server(up: types.ModuleType, tmp_path: Path) -> Iterator[Path]:
    folder = tmp_path / "aura-out"
    (folder / "keys").mkdir(parents=True)
    (folder / "keys/key.pem").write_text("secret")
    handler = type("Handler", (serve_updates.Handler,), {"folder": folder})
    handler.log_message = lambda *_: None
    http = serve_updates.Server(("127.0.0.1", 0), handler)
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", http.server_port))
    threads = [
        threading.Thread(target=http.serve_forever, daemon=True),
        threading.Thread(target=serve_updates.answer_devices, args=(sock,), daemon=True),
    ]
    for thread in threads:
        thread.start()
    up.PORT = http.server_port
    up.broadcast_targets = lambda: [(None, "127.0.0.1")]
    yield folder
    http.shutdown()
    http.server_close()
    sock.close()


def _build(folder: Path, update: tuple[str, str], data: bytes) -> None:
    path = folder / update[0]
    path.mkdir()
    (path / "bundle.raucb").write_bytes(data)
    offer = {
        "version": update[0],
        "build": update[1],
        "sha256": hashlib.sha256(data).hexdigest(),
        "size": len(data),
    }
    (path / "update.json").write_text(json.dumps(offer))


def test_the_device_finds_the_computer_and_gets_the_newest_build(
    up: types.ModuleType, server: Path
) -> None:
    _build(server, NEW, DATA)
    _build(server, OLD, b"old")
    base, update, sha256, size = up.real_look()
    assert update == NEW
    up.real_download(base, sha256, size, up.bridge)
    assert up.BUNDLE.read_bytes() == DATA
    with pytest.raises(OSError, match="not complete"):
        up.real_download(base, "0" * 64, size, up.bridge)
    assert not up.BUNDLE.exists()
    up.bridge.receiver = True
    with pytest.raises(up.Busy):
        up.real_download(base, sha256, size, up.bridge)
    assert not up.BUNDLE.exists()


def test_the_server_gives_no_other_file(up: types.ModuleType, server: Path) -> None:
    _build(server, NEW, DATA)
    for path in ("keys/key.pem", "../aura-out/keys/key.pem", "%2e/keys/key.pem", ""):
        with pytest.raises(urllib.error.HTTPError, match="404"):
            urllib.request.urlopen(f"http://127.0.0.1:{up.PORT}/{path}", timeout=5)


def test_a_build_that_is_not_complete_is_not_given(server: Path) -> None:
    _build(server, OLD, b"old")
    _build(server, NEW, DATA)
    (server / NEW[0] / "bundle.raucb").write_bytes(DATA[:3])
    assert serve_updates.newest_build(server) == server / OLD[0]


def test_the_device_and_the_server_use_the_same_words(up: types.ModuleType) -> None:
    for name in ("PORT", "QUESTION", "ANSWER"):
        assert getattr(up, name) == getattr(serve_updates, name)


# GVCP


def test_the_control_of_a_receiver_is_read_from_the_bridge(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("SKELLYVISION_ROOT", str(tmp_path))
    module = types.ModuleType("skellyvision_update")
    path = OVERLAY / "usr/bin/skellyvision-update"
    exec(compile(path.read_text(encoding="utf-8"), str(path), "exec"), module.__dict__)
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    (tmp_path / "userdata").mkdir()
    config = f'gvcp_bind = "0.0.0.0"\ngvcp_port = {sock.getsockname()[1]}\n'
    (tmp_path / "userdata/bridge.toml").write_text(config)
    answers = [(0, 0), (0, 2), (0x8006, 0), (0x8006, 0)]
    questions = []

    def serve() -> None:
        for status, value in answers:
            data, client = sock.recvfrom(1024)
            _, _, command, _, number = struct.unpack(">BBHHH", data[:8])
            questions.append((command, data[8:].hex()))
            sock.sendto(struct.pack(">HHHHI", status, command + 1, 4, number, value), client)

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    bridge = module.Bridge()
    assert [bridge.controlled() for _ in range(3)] == [False, True, True]
    with pytest.raises(module.Busy):
        bridge.take()
    thread.join(5)
    sock.close()
    assert questions == [(0x80, "00000a00")] * 3 + [(0x82, "00000a0000000002")]


def test_a_bad_value_in_the_bridge_config_gives_the_default(up: types.ModuleType, tmp_path: Path) -> None:
    del up  # It made the folders.
    module = types.ModuleType("skellyvision_update")
    path = OVERLAY / "usr/bin/skellyvision-update"
    exec(compile(path.read_text(encoding="utf-8"), str(path), "exec"), module.__dict__)
    (tmp_path / "userdata/bridge.toml").write_text('gvcp_bind = "x"\ngvcp_port = "y"\n')
    assert module.Bridge().address == ("127.0.0.1", 3956)
