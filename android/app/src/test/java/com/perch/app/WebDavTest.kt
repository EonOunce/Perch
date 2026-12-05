package com.perch.app

import com.perch.app.sync.SyncException
import com.perch.app.sync.WebDav
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class WebDavTest {
    private lateinit var server: MockWebServer

    @Before
    fun setUp() {
        server = MockWebServer().apply { start() }
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    @Test
    fun missing_file_is_null_not_an_error() {
        val dav = WebDav(server.url("/dav/").toString(), "a@b.c", "p")
        server.enqueue(MockResponse().setResponseCode(404))
        assertNull(dav.fetch("Perch/sync/perch.json"))
        server.enqueue(MockResponse().setResponseCode(409))
        assertNull(dav.fetch("Perch/sync/perch.json"))
    }

    @Test
    fun fetch_keeps_etag_and_store_uses_conditions() {
        val dav = WebDav(server.url("/dav/").toString(), "a@b.c", "p")
        server.enqueue(
            MockResponse().setResponseCode(200).setHeader("ETag", "\"V1\"").setBody("{\"schemaVersion\":1}"),
        )
        val doc = dav.fetch("Perch/sync/perch.json")!!
        assertEquals("\"V1\"", doc.etag)
        assertEquals("{\"schemaVersion\":1}", doc.body)
        server.takeRequest()

        server.enqueue(MockResponse().setResponseCode(201))
        dav.store("Perch/sync/perch.json", "{}", doc.etag)
        val put = server.takeRequest()
        assertEquals("PUT", put.method)
        assertEquals("\"V1\"", put.getHeader("If-Match"))
        assertTrue(put.getHeader("Authorization")!!.startsWith("Basic "))

        server.enqueue(MockResponse().setResponseCode(201))
        dav.store("Perch/sync/perch.json", "{}", null)
        assertEquals("*", server.takeRequest().getHeader("If-None-Match"))
    }

    @Test
    fun a_conflict_is_reported_and_not_retried_blindly() {
        val dav = WebDav(server.url("/dav/").toString(), "a@b.c", "p")
        server.enqueue(MockResponse().setResponseCode(412))
        val error = runCatching { dav.store("Perch/sync/perch.json", "{}", "\"V1\"") }.exceptionOrNull()
        assertTrue(error is SyncException)
    }
}