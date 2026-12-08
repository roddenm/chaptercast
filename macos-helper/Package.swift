// swift-tools-version: 6.0
// Chaptercast's Neural Engine helper: runs NVIDIA Parakeet through CoreML with FluidAudio.
// Built by make-mac-app.sh and placed next to the main program inside Chaptercast.app.
import PackageDescription

let package = Package(
    name: "chaptercast-ane",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/FluidInference/FluidAudio.git", exact: "0.18.3")
    ],
    targets: [
        .executableTarget(
            name: "chaptercast-ane",
            dependencies: [.product(name: "FluidAudio", package: "FluidAudio")],
            path: "Sources"
        )
    ],
    swiftLanguageModes: [.v5]
)
