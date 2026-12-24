"""The check that a build kept each line of a Kconfig fragment."""

from __future__ import annotations

from pathlib import Path

import check_image_config as cic

IMAGE_DIR = Path(cic.__file__).resolve().parents[1] / "images" / "luckfox-aura"


def test_a_dropped_symbol_is_reported() -> None:
    fragment = "CONFIG_NET_SCHED=y\nCONFIG_NET_SCH_FQ=y\n"
    assert cic.lost_lines(fragment, "CONFIG_X=1\n" + fragment) == []
    for final in ("CONFIG_NET_SCHED=y\n", "CONFIG_NET_SCHED=y\nCONFIG_NET_SCH_FQ=m\n"):
        lost = cic.lost_lines(fragment, final)
        assert len(lost) == 1
        assert lost[0].startswith("CONFIG_NET_SCH_FQ:")


def test_a_similar_name_does_not_count() -> None:
    assert cic.lost_lines("CONFIG_MD=y\n", "CONFIG_MD_RAID=y\n# CONFIG_MD is not set\n")


def test_not_set_and_later_line() -> None:
    fragment = "BR2_A=y\n# BR2_A is not set\n"
    assert cic.lost_lines(fragment, "") == []
    assert cic.lost_lines(fragment, "# BR2_A is not set\n") == []
    assert len(cic.lost_lines(fragment, "BR2_A=y\n")) == 1


def test_main_result(tmp_path: Path) -> None:
    fragment = IMAGE_DIR / "kernel.config"
    final = tmp_path / ".config"
    assert cic.main([str(fragment), str(final)]) == 1  # no final .config
    final.write_text(fragment.read_text())
    assert cic.main([str(fragment), str(final)]) == 0
    final.write_text(
        fragment.read_text().replace(
            "CONFIG_NET_SCH_FQ=y", "# CONFIG_NET_SCH_FQ is not set"
        )
    )
    assert cic.main([str(fragment), str(final)]) == 1


def test_the_image_asks_for_fq_and_tc() -> None:
    kernel = cic.parse_config((IMAGE_DIR / "kernel.config").read_text())
    assert kernel["CONFIG_NET_SCHED"] == "y"
    assert kernel["CONFIG_NET_SCH_FQ"] == "y"
    buildroot = cic.parse_config((IMAGE_DIR / "buildroot.config").read_text())
    assert buildroot["BR2_PACKAGE_IPROUTE2"] == "y"
