// A picture's subject without its background, by macOS's own Vision (no
// model to install, nothing leaves the computer): cutout <in> <out.png>.
import CoreImage
import Foundation
import Vision

let args = CommandLine.arguments
guard args.count == 3, let image = CIImage(contentsOf: URL(fileURLWithPath: args[1])) else {
    FileHandle.standardError.write("cannot open the picture\n".data(using: .utf8)!)
    exit(2)
}
let request = VNGenerateForegroundInstanceMaskRequest()
let handler = VNImageRequestHandler(ciImage: image)
do {
    try handler.perform([request])
    guard let found = request.results?.first, !found.allInstances.isEmpty else {
        FileHandle.standardError.write("no subject was found in the picture\n".data(using: .utf8)!)
        exit(3)
    }
    let cut = try found.generateMaskedImage(
        ofInstances: found.allInstances, from: handler, croppedToInstancesExtent: false)
    try CIContext().writePNGRepresentation(
        of: CIImage(cvPixelBuffer: cut), to: URL(fileURLWithPath: args[2]), format: .RGBA8,
        colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!)
} catch {
    FileHandle.standardError.write("\(error.localizedDescription)\n".data(using: .utf8)!)
    exit(1)
}
