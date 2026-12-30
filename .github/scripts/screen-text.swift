// Print Every Line of Text Recognized in a Screenshot
import Foundation
import Vision

let request = VNRecognizeTextRequest()
let picture = URL(fileURLWithPath: CommandLine.arguments[1])
try VNImageRequestHandler(url: picture).perform([request])
for line in request.results ?? [] {
    if let text = line.topCandidates(1).first { print(text.string) }
}
