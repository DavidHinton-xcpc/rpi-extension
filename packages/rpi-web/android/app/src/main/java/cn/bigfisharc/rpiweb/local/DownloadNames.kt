package cn.bigfisharc.rpiweb.local

import java.net.URI
import java.nio.charset.Charset
import java.nio.charset.StandardCharsets
import java.util.Locale

/** Pure filename resolution shared by Android downloads and their unit tests. */
object DownloadNames {
    fun resolve(contentDisposition: String?, url: String): String {
        dispositionFileName(contentDisposition)?.let { return it }
        return urlFileName(url) ?: "download"
    }

    private fun dispositionFileName(header: String?): String? {
        if (header.isNullOrBlank()) return null
        var preferred: String? = null
        var fallback: String? = null
        for (parameter in splitParameters(header).drop(1)) {
            val separator = parameter.indexOf('=')
            if (separator <= 0) continue
            val key = parameter.substring(0, separator).trim().lowercase(Locale.ROOT)
            val rawValue = parameter.substring(separator + 1).trim()
            when (key) {
                "filename" -> fallback = unquote(rawValue)
                "filename*" -> decodeExtended(rawValue)?.let { preferred = it }
            }
        }
        return clean(preferred) ?: clean(fallback)
    }

    private fun splitParameters(header: String): List<String> {
        val parts = mutableListOf<String>()
        val current = StringBuilder()
        var quoted = false
        var escaped = false
        for (character in header) {
            when {
                escaped -> {
                    current.append(character)
                    escaped = false
                }
                quoted && character == '\\' -> {
                    current.append(character)
                    escaped = true
                }
                character == '"' -> {
                    quoted = !quoted
                    current.append(character)
                }
                character == ';' && !quoted -> {
                    parts.add(current.toString().trim())
                    current.setLength(0)
                }
                else -> current.append(character)
            }
        }
        parts.add(current.toString().trim())
        return parts
    }

    private fun unquote(value: String): String {
        if (value.length < 2 || !value.startsWith('"') || !value.endsWith('"')) return value
        val inner = value.substring(1, value.length - 1)
        val result = StringBuilder()
        var escaped = false
        for (character in inner) {
            when {
                escaped -> {
                    result.append(character)
                    escaped = false
                }
                character == '\\' -> escaped = true
                else -> result.append(character)
            }
        }
        return result.toString()
    }

    private fun decodeExtended(value: String): String? {
        val pieces = value.split('\'', limit = 3)
        if (pieces.size != 3) return null
        val charset = try {
            Charset.forName(pieces[0].ifBlank { "UTF-8" })
        } catch (_: Exception) {
            return null
        }
        return percentDecode(pieces[2], charset)
    }

    private fun percentDecode(value: String, charset: Charset): String? {
        val bytes = mutableListOf<Byte>()
        var index = 0
        while (index < value.length) {
            val character = value[index]
            if (character == '%' && index + 2 < value.length) {
                val high = hexValue(value[index + 1])
                val low = hexValue(value[index + 2])
                if (high == null || low == null) return null
                bytes.add(((high shl 4) or low).toByte())
                index += 3
            } else {
                bytes.addAll(character.toString().toByteArray(StandardCharsets.UTF_8).asList())
                index += 1
            }
        }
        return String(bytes.toByteArray(), charset)
    }

    private fun hexValue(character: Char): Int? = when (character) {
        in '0'..'9' -> character - '0'
        in 'a'..'f' -> character - 'a' + 10
        in 'A'..'F' -> character - 'A' + 10
        else -> null
    }

    private fun urlFileName(url: String): String? {
        val parsed = try {
            URI(url)
        } catch (_: Exception) {
            return null
        }
        val pathValue = parsed.query?.split('&')?.firstOrNull { it.startsWith("path=", ignoreCase = true) }
            ?.substringAfter('=', "")
            ?.let { percentDecode(it, StandardCharsets.UTF_8) }
            ?.let(::clean)
        if (pathValue != null) return pathValue
        val rawPath = parsed.rawPath.orEmpty()
        val last = rawPath.substringAfterLast('/', "")
        return percentDecode(last, StandardCharsets.UTF_8)?.let(::clean)
    }

    private fun clean(value: String?): String? {
        if (value.isNullOrBlank()) return null
        val parts = value.split('/', '\\').filter { it.isNotBlank() && it != "." && it != ".." }
        val base = parts.lastOrNull() ?: return null
        val cleaned = buildString(base.length) {
            for (character in base) {
                append(
                    if (character.code < 0x20 || character.code == 0x7f || character == '"' || character == '\\' || character == '/') {
                        '_'
                    } else {
                        character
                    },
                )
            }
        }.trim()
        return cleaned.takeUnless { it.isEmpty() || it == "." || it == ".." }
    }
}
