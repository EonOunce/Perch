package com.perch.app

import com.perch.app.sync.PreconditionFailedException
import com.perch.app.sync.RemoteFetch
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
    fun a_conditional_get_sends_the_etag_and_maps_304_to_not_modified() {
        val dav = WebDav(server.url("/dav/").toString(), "a@b.c", "p")
        server.enqueue(MockResponse().setResponseCode(304))
        assertTrue(dav.fetchConditional("Perch/study.json", "\"V2\"") is RemoteFetch.NotModified)
        assertEquals("\"V2\"", server.takeRequest().getHeader("If-None-Match"))

        server.enqueue(MockResponse().setResponseCode(404))
        assertTrue(dav.fetchConditional("Perch/study.json", null) is RemoteFetch.Missing)
        assertNull(server.takeRequest().getHeader("If-None-Match"))

        server.enqueue(
            MockResponse().setResponseCode(200).setHeader("ETag", "\"V3\"").setBody("{}"),
        )
        val found = dav.fetchConditional("Perch/study.json", "\"V2\"")
        assertTrue(found is RemoteFetch.Found)
        assertEquals("\"V3\"", (found as RemoteFetch.Found).doc.etag)
    }

    @Test
    fun store_returns_the_new_etag_from_the_server() {
        val dav = WebDav(server.url("/dav/").toString(), "a@b.c", "p")
        server.enqueue(MockResponse().setResponseCode(204).setHeader("ETag", "\"V9\""))
        assertEquals("\"V9\"", dav.store("Perch/study.json", "{}", "\"V8\""))
    }

    @Test
    fun a_conflict_is_reported_and_not_retried_blindly() {
        val dav = WebDav(server.url("/dav/").toString(), "a@b.c", "p")
        server.enqueue(MockResponse().setResponseCode(412))
        val error = runCatching { dav.store("Perch/sync/perch.json", "{}", "\"V1\"") }.exceptionOrNull()
        assertTrue(error is PreconditionFailedException)
    }
}