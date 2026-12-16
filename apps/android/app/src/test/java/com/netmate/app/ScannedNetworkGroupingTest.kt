package com.netmate.app

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

class ScannedNetworkGroupingTest {
    @Test
    fun groupsByNameAndSecurityAndKeepsAllAccessPointAddresses() {
        val stronger = network("Campus", "wpa2", -42, "00:00:00:00:00:02")
        val weaker = network("Campus", "WPA2-PSK", -74, "00:00:00:00:00:01")
        val open = network("Campus", "open", -60, "00:00:00:00:00:03")
        val guest = network("Guest", "open", -78, "00:00:00:00:00:04")
        val hidden = network("", "open", -20, "00:00:00:00:00:05")

        assertEquals(
            listOf(listOf(stronger, weaker), listOf(open), listOf(guest)),
            groupScannedNetworks(listOf(weaker, guest, open, hidden, stronger)).toList(),
        )
    }

    private fun network(ssid: String, security: String, rssi: Int, bssid: String) =
        JSONObject().put("ssid", ssid).put("security", security).put("rssi", rssi).put("bssid", bssid)
}
