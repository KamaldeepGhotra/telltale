import SwiftUI

/// Two gauges side by side, to be read at a glance.
struct GaugePair: View {
    let choice: GaugeChoice
    let left: Double?
    let right: Double?

    var body: some View {
        HStack(spacing: 16) {
            gauge(choice.left, left)
            gauge(choice.right, right)
        }
    }

    private func gauge(_ gauge: CarGauge, _ value: Double?) -> some View {
        Group {
            switch choice.look {
            case .ring: RingGauge(gauge: gauge, value: value)
            case .needle: NeedleGauge(gauge: gauge, value: value)
            case .digital: DigitalGauge(gauge: gauge, value: value)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(gauge.name)
        .accessibilityValue(value == nil ? "Unknown" : "\(gauge.text(value)) \(gauge.unit)")
    }
}

private extension CarGauge {
    func color(_ value: Double?) -> Color {
        switch self {
        // Red from 110 °C, the same limit as in the recorder's rules.toml.
        case .coolant: (value ?? 0) < 70 ? .blue : (value ?? 0) < 110 ? .green : .red
        case .fuelLevel: (value ?? 100) < 12 ? .orange : .green
        case .battery, .fuelUse: .green
        case .torque, .power, .rpm: .orange
        case .intakeAir, .outsideAir: .blue
        case .speed, .boost, .load, .throttle, .fuelPressure: .cyan
        }
    }

    /// From 0 to 1.
    func filled(_ value: Double?) -> Double {
        guard let value else { return 0 }
        return min(max((value - range.lowerBound) / (range.upperBound - range.lowerBound), 0), 1)
    }
}

/// Three quarters of a circle, open at the bottom.
private struct Arc: View {
    let part: Double
    let color: Color
    let width: Double

    var body: some View {
        Circle()
            .trim(from: 0, to: 0.75 * part)
            .stroke(color, style: StrokeStyle(lineWidth: width, lineCap: .round))
            .rotationEffect(.degrees(135))
            .padding(width / 2)
    }
}

private struct RingGauge: View {
    let gauge: CarGauge
    let value: Double?

    var body: some View {
        // Letters grow and shrink with the dial, because each place gives it another size.
        GeometryReader { space in dial(min(space.size.width, space.size.height)) }
            .aspectRatio(1, contentMode: .fit)
    }

    private func dial(_ size: Double) -> some View {
        ZStack {
            Arc(part: 1, color: gauge.color(value), width: 6).opacity(0.25)
            if value != nil { Arc(part: gauge.filled(value), color: gauge.color(value), width: 6) }
            VStack(spacing: 0) {
                Text(gauge.text(value))
                    .font(.system(size: size * 0.29, weight: .bold, design: .rounded))
                    .monospacedDigit()
                Text(gauge.unit).font(.system(size: size * 0.13)).foregroundStyle(.secondary)
            }
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .padding(.horizontal, 9)
        }
        .overlay(alignment: .bottom) { Text(gauge.name).font(.system(size: size * 0.125, weight: .semibold)).fixedSize() }
    }
}

/// Like a classic round instrument.
private struct NeedleGauge: View {
    let gauge: CarGauge
    let value: Double?
    private let marks = 10

    var body: some View {
        GeometryReader { space in
            let radius = min(space.size.width, space.size.height) / 2
            ZStack {
                ForEach(0...marks, id: \.self) { i in
                    let long = i.isMultiple(of: 5)
                    Capsule()
                        .fill(.primary.opacity(long ? 0.9 : 0.45))
                        .frame(width: long ? 2.5 : 1.5, height: radius * (long ? 0.2 : 0.12))
                        .offset(y: -radius * (long ? 0.9 : 0.94))
                        .rotationEffect(angle(Double(i) / Double(marks)))
                }
                if value != nil {
                    Capsule()
                        .fill(gauge.color(value))
                        .frame(width: 4, height: radius * 0.72)
                        .offset(y: -radius * 0.36)
                        .rotationEffect(angle(gauge.filled(value)))
                }
                Circle().fill(.primary).frame(width: radius * 0.18)
                VStack(spacing: 0) {
                    Text("\(gauge.text(value)) \(Text(gauge.unit).font(.system(size: radius * 0.22)).foregroundStyle(.secondary))")
                        .font(.system(size: radius * 0.36, weight: .bold, design: .rounded))
                        .monospacedDigit()
                    Text(gauge.name).font(.system(size: radius * 0.25, weight: .semibold))
                }
                .fixedSize()
                .offset(y: radius * 0.66)
            }
            .frame(width: space.size.width, height: space.size.height)
        }
        .aspectRatio(1, contentMode: .fit)
    }

    private func angle(_ part: Double) -> Angle { .degrees(-115 + 230 * part) }
}

private struct DigitalGauge: View {
    let gauge: CarGauge
    let value: Double?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(gauge.name).font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary)
            HStack(alignment: .firstTextBaseline, spacing: 3) {
                Text(gauge.text(value))
                    .font(.system(size: 34, weight: .bold, design: .rounded))
                    .monospacedDigit()
                Text(gauge.unit).font(.system(size: 11)).foregroundStyle(.secondary)
            }
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .frame(height: 38)
            GeometryReader { space in
                Capsule().fill(gauge.color(value).opacity(0.25))
                Capsule().fill(gauge.color(value)).frame(width: space.size.width * gauge.filled(value))
            }
            .frame(height: 5)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
