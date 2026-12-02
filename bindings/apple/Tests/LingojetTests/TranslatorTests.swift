import Foundation
import XCTest
@testable import Lingojet

/// The Swift bindings, with the local en-fr model (scripts/fetch_test_models.py);
/// skipped without it, unless LINGOJET_REQUIRE_MODELS is set.
final class TranslatorTests: XCTestCase {
    private func translator() throws -> Translator {
        let models = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../../../../models/enfr")
            .standardized
        let model = models.appendingPathComponent("model.enfr.intgemm.alphas.bin").path
        let vocab = models.appendingPathComponent("vocab.enfr.spm").path
        guard FileManager.default.fileExists(atPath: model) else {
            if let required = ProcessInfo.processInfo.environment["LINGOJET_REQUIRE_MODELS"], !required.isEmpty {
                XCTFail("LINGOJET_REQUIRE_MODELS is set but the en-fr model is absent")
            }
            throw XCTSkip("the en-fr model is absent (run scripts/fetch_test_models.py)")
        }
        return try Translator.fromFiles(
            from: "en", to: "fr", model: model,
            sourceVocabulary: vocab, targetVocabulary: vocab, threads: 0
        )
    }

    func testTranslatesTextTextsAndHtml() throws {
        let translator = try translator()
        XCTAssertEqual(translator.sourceLanguage(), "en")
        XCTAssertEqual(translator.targetLanguage(), "fr")
        XCTAssertNil(translator.pivot())
        let text = translator.translate(text: "Hello, how are you today?")
        XCTAssertTrue(text.contains("Bonjour"), text)
        let texts = translator.translateTexts(texts: ["Thank you.", "Good morning."])
        XCTAssertEqual(texts.count, 2)
        XCTAssertTrue(texts[0].contains("Merci"), texts.joined(separator: " | "))
        let html = try translator.translateHtml(html: #"<p>Read <a href="/about">our story</a> today.</p>"#)
        XCTAssertTrue(html.contains(#"<a href="/about">"#), html)
    }

    func testTranslatesOffTheMainThread() async throws {
        let translator = try translator()
        let text = await Task.detached { translator.translate(text: "Thank you.") }.value
        XCTAssertTrue(text.contains("Merci"), text)
    }

    func testErrorsAreThrown() {
        XCTAssertThrowsError(try Translator.fromFiles(
            from: "en", to: "fr", model: "/no/such/model.bin",
            sourceVocabulary: "/no/such/vocab.spm", targetVocabulary: "/no/such/vocab.spm", threads: 1
        ))
        XCTAssertFalse(lingojetKernel().isEmpty)
        XCTAssertFalse(lingojetVersion().isEmpty)
    }
}
