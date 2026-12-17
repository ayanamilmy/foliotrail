// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "FolioTrailMac",
    platforms: [
        .macOS(.v14),
    ],
    products: [
        .executable(name: "FolioTrailMac", targets: ["FolioTrailMac"]),
    ],
    targets: [
        .target(
            name: "CFolioTrail",
            path: "Sources/CFolioTrail",
            publicHeadersPath: "include"
        ),
        .executableTarget(
            name: "FolioTrailMac",
            dependencies: ["CFolioTrail"],
            path: "Sources/FolioTrailMac",
            linkerSettings: [
                .unsafeFlags([
                    "-L", "../target/release",
                    "-L", "../target/debug",
                ]),
                .linkedLibrary("foliotrail_ffi"),
                .linkedFramework("AppKit"),
                .linkedFramework("Foundation"),
                .linkedFramework("Security"),
                .linkedFramework("QuickLookThumbnailing"),
                .linkedFramework("Quartz"),
                .linkedFramework("PDFKit"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("UniformTypeIdentifiers"),
            ]
        ),
    ]
)
