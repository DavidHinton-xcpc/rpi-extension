package cn.bigfisharc.rpiweb.local

import org.junit.Assert.assertEquals
import org.junit.Test

class DownloadNamesTest {
    @Test fun prefersExtendedFileName() {
        assertEquals(
            "预算 2026.txt",
            DownloadNames.resolve(
                "attachment; filename=\"__ 2026.txt\"; filename*=UTF-8''%E9%A2%84%E7%AE%97%202026.txt",
                "https://workspace.example/api/v1/projects/p/download?path=budget.txt",
            ),
        )
    }

    @Test fun fallsBackToPlainFileName() {
        assertEquals(
            "plain text.txt",
            DownloadNames.resolve(
                "attachment; filename=\"plain text.txt\"",
                "https://workspace.example/api/v1/projects/p/download?path=other.txt",
            ),
        )
    }

    @Test fun sanitizesQuotesSeparatorsAndControls() {
        assertEquals(
            "safe.txt",
            DownloadNames.resolve(
                "attachment; filename=\"../safe.txt\"",
                "https://workspace.example/download",
            ),
        )
        assertEquals(
            "line_break.txt",
            DownloadNames.resolve(
                "attachment; filename=\"line\nbreak.txt\"",
                "https://workspace.example/download",
            ),
        )
    }

    @Test fun fallsBackToUrlPathFileName() {
        assertEquals(
            "manual.bin",
            DownloadNames.resolve(null, "https://workspace.example/api/v1/projects/p/download?path=assets%2Fmanual.bin"),
        )
        assertEquals(
            "download",
            DownloadNames.resolve(null, "https://workspace.example/api/v1/projects/p/download/"),
        )
    }
}
