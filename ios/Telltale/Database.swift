import Foundation

enum Database {
    /// The file holds the car's VIN and every trip, so its folder is left out of iCloud backups.
    static let path: String = {
        var folder = URL.applicationSupportDirectory.appending(path: "Drives")
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try folder.setResourceValues(values)
        } catch {
            // Saving to a folder that would be backed up would break a promise to the user.
            fatalError("Could not prepare private storage: \(error)")
        }
        return folder.appending(path: "telltale.sqlite").path(percentEncoded: false)
    }()
}
