// swift-tools-version:5.9
// Lingojet for Swift: on-device translation on iOS and macOS.
// LingojetFFI.xcframework is built by bindings/apple/build.sh.
import PackageDescription

let package = Package(
    name: "Lingojet",
    platforms: [.iOS(.v15), .macOS(.v12)],
    products: [
        .library(name: "Lingojet", targets: ["Lingojet"]),
    ],
    targets: [
        .binaryTarget(name: "LingojetFFI", path: "bindings/apple/LingojetFFI.xcframework"),
        .target(
            name: "Lingojet",
            dependencies: ["LingojetFFI"],
            path: "bindings/apple/Sources/Lingojet",
            linkerSettings: [.linkedFramework("SystemConfiguration")]
        ),
        .testTarget(
            name: "LingojetTests",
            dependencies: ["Lingojet"],
            path: "bindings/apple/Tests/LingojetTests"
        ),
    ]
)
