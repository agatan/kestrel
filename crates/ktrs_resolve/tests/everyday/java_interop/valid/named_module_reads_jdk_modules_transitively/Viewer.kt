// Valid: `java.desktop` requires `java.xml` transitively, so its packages are visible too.
package com.example.viewer

import javax.swing.JFrame
import javax.xml.parsers.DocumentBuilderFactory

fun open(title: String): JFrame {
    val document = DocumentBuilderFactory.newInstance().newDocumentBuilder().newDocument()
    return JFrame("$title ${document.xmlVersion}")
}
