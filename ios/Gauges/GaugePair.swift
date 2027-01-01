import SwiftUI

/// Coolant and boost side by side, to be read at a glance.
struct GaugePair: View {
    let coolantC: Double?
    let boostBar: Double?

    var body: some View {
        HStack(spacing: 16) {
            Dial(name: "Coolant", unit: "°C", value: coolantC, digits: 0, range: 40...130, color: coolantColor)
            Dial(name: "Boost", unit: "bar", value: boostBar, digits: 1, range: 0...1.6, color: .cyan)
        }
    }

    /// Red from 110 °C, the same limit as in the recorder's rules.toml.
    private var coolantColor: Color {
        switch coolantC ?? 0 {
        case ..<70: .blue
        case ..<110: .green
        default: .red
        }
    }
}

private struct Dial: View {
    let name: String
    let unit: String
    let value: Double?
    let digits: Int
    let range: ClosedRange<Double>
    let color: Color

    /// Three quarters of a circle, open at the bottom.
    private let sweep = 0.75

    var body: some View {
        ZStack {
            arc(1).opacity(0.25)
            arc(filled)
            VStack(spacing: 0) {
                Text(value?.formatted(.number.precision(.fractionLength(digits))) ?? "–")
                    .font(.system(size: 24, weight: .bold, design: .rounded))
                    .monospacedDigit()
                Text(unit).font(.system(size: 11)).foregroundStyle(.secondary)
            }
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .padding(.horizontal, 9)
        }
        .overlay(alignment: .bottom) { Text(name).font(.system(size: 10, weight: .semibold)) }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name)
        .accessibilityValue(value.map { "\($0.formatted(.number.precision(.fractionLength(digits)))) \(unit)" } ?? "Unknown")
    }

    private var filled: Double {
        guard let value else { return 0 }
        return min(max((value - range.lowerBound) / (range.upperBound - range.lowerBound), 0), 1)
    }

    private func arc(_ part: Double) -> some View {
        Circle()
            .trim(from: 0, to: sweep * part)
            .stroke(color, style: StrokeStyle(lineWidth: 6, lineCap: .round))
            .rotationEffect(.degrees(135))
            .padding(3)
    }
}
