package com.idazmahai.phone

import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Test

class ServerTest {
    private val web = MockWebServer()
    private lateinit var address: String
    private lateinit var server: Server

    @Before
    fun start() {
        web.start()
        address = web.url("/").toString().removeSuffix("/")
        server = Server(address, "secret")
    }

    @After
    fun stop() = web.close()

    private fun answer(body: String, code: Int = 200, vararg headers: Pair<String, String>) {
        val b = MockResponse.Builder().code(code).body(body)
        headers.forEach { (k, v) -> b.addHeader(k, v) }
        web.enqueue(b.build())
    }

    @Test
    fun loggingInGivesAToken() {
        answer("""{"token":"abc"}""")
        assertEquals("abc", Server.login(address, "a \"quoted\" one", "Phone"))
        val sent = web.takeRequest()
        assertEquals("""{"password":"a \"quoted\" one","name":"Phone","kind":"phone"}""", sent.body!!.utf8())
        answer("""{"error":"the password is wrong"}""", 401)
        val e = assertThrows(ServerException::class.java) { Server.login(address, "x", "Phone") }
        assertEquals(401 to "the password is wrong", e.status to e.message)
        answer("<html>")
        assertThrows(ServerException::class.java) { Server.login(address, "x", "Phone") }
    }

    @Test
    fun theStateIsFetchedOnlyWhenItChanged() {
        answer("{}", 200, "ETag" to "W/\"m1\"")
        assertEquals(Fresh("\"m1\"", "{}"), server.state(null))
        assertEquals("Bearer secret", web.takeRequest().headers["Authorization"])
        answer("", 304)
        assertNull(server.state("\"m1\""))
        assertEquals("\"m1\"", web.takeRequest().headers["If-None-Match"])
    }

    @Test
    fun theServerSaysWhatChanged() {
        answer("event: state\ndata: m1\n\n: \n\nevent: alert\ndata: 3\n\n")
        val got = mutableListOf<Pair<String, String>>()
        server.events({ what, data -> got += what to data }) {}
        assertEquals(listOf("state" to "m1", "alert" to "3"), got)
    }

    @Test
    fun theTokenGoesNowhereElse() {
        assertEquals("Bearer secret", server.authorization("$address/api/images/x"))
        assertNull(server.authorization("https://example.com/x"))
        assertNull(server.authorization("$address.example.com/x"))
    }

    @Test
    fun withoutFirebaseThereAreNoSettings() {
        answer("null")
        assertNull(server.pushSettings())
        answer("""{"project":"p","sender":"1","app":"a","key":"k"}""")
        assertEquals(PushSettings("p", "1", "a", "k"), server.pushSettings())
    }
}
