import type { QrCorners, QrFrame, QrPattern } from "../api/client";

interface QrPreviewGraphicProps {
  color: string;
  pattern: QrPattern;
  corners: QrCorners;
  frame: QrFrame;
}

// Decorative 21x21 sample matrix (non-finder modules) for instant style preview.
const SAMPLE_CELLS: ReadonlyArray<readonly [number, number]> = [
  [8, 0], [10, 0], [12, 0],
  [9, 1], [11, 1], [12, 1],
  [8, 2], [9, 2], [11, 2],
  [10, 3], [12, 3],
  [8, 4], [10, 4], [11, 4],
  [9, 5], [12, 5],
  [8, 6], [10, 6], [12, 6],
  [0, 8], [2, 8], [3, 8], [5, 8], [6, 8], [8, 8], [10, 8], [13, 8], [15, 8], [17, 8], [19, 8],
  [1, 9], [4, 9], [7, 9], [9, 9], [11, 9], [12, 9], [14, 9], [16, 9], [18, 9], [20, 9],
  [0, 10], [2, 10], [5, 10], [6, 10], [8, 10], [10, 10], [13, 10], [15, 10], [19, 10],
  [1, 11], [3, 11], [4, 11], [9, 11], [11, 11], [14, 11], [17, 11], [18, 11], [20, 11],
  [0, 12], [2, 12], [6, 12], [8, 12], [10, 12], [12, 12], [13, 12], [16, 12], [19, 12],
  [9, 13], [11, 13], [14, 13], [15, 13], [17, 13], [20, 13],
  [8, 14], [10, 14], [12, 14], [14, 14], [18, 14], [19, 14],
  [9, 15], [11, 15], [13, 15], [16, 15], [17, 15], [20, 15],
  [8, 16], [10, 16], [14, 16], [15, 16], [18, 16], [19, 16],
  [9, 17], [12, 17], [13, 17], [16, 17], [20, 17],
  [8, 18], [10, 18], [11, 18], [14, 18], [17, 18], [19, 18],
  [9, 19], [12, 19], [15, 19], [16, 19], [18, 19],
  [8, 20], [11, 20], [13, 20], [14, 20], [17, 20], [20, 20],
];

const FINDERS: ReadonlyArray<readonly [number, number]> = [
  [0, 0],
  [14, 0],
  [0, 14],
];

export function QrPreviewGraphic({
  color,
  pattern,
  corners,
  frame,
}: QrPreviewGraphicProps) {
  const outerRx = corners === "rounded" ? 1.6 : 0;
  const innerRx = corners === "rounded" ? 0.9 : 0;
  const extraH = frame === "scan_me" ? 5.2 : 0;
  const viewH = 26 + extraH;
  const svgH = Math.round(204 * (viewH / 26));

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox={`-2.5 -2.5 26 ${viewH}`}
      width="204"
      height={svgH}
      role="img"
      aria-label="Standard QR Code preview"
    >
      <rect x="-2.5" y="-2.5" width="26" height={viewH} fill="#ffffff" />
      {FINDERS.map(([fx, fy]) => (
        <g key={`${fx}-${fy}`}>
          <rect x={fx} y={fy} width={7} height={7} rx={outerRx} fill={color} />
          <rect
            x={fx + 1}
            y={fy + 1}
            width={5}
            height={5}
            rx={innerRx}
            fill="#ffffff"
          />
          <rect
            x={fx + 2}
            y={fy + 2}
            width={3}
            height={3}
            rx={innerRx}
            fill={color}
          />
        </g>
      ))}
      {SAMPLE_CELLS.map(([mx, my]) => {
        if (pattern === "dots") {
          return (
            <circle
              key={`${mx}-${my}`}
              cx={mx + 0.5}
              cy={my + 0.5}
              r={0.42}
              fill={color}
            />
          );
        }
        if (pattern === "rounded") {
          return (
            <rect
              key={`${mx}-${my}`}
              x={mx + 0.06}
              y={my + 0.06}
              width={0.88}
              height={0.88}
              rx={0.28}
              fill={color}
            />
          );
        }
        return (
          <rect
            key={`${mx}-${my}`}
            x={mx}
            y={my}
            width={1}
            height={1}
            fill={color}
          />
        );
      })}
      {(frame === "border" || frame === "scan_me") && (
        <rect
          x="-1.6"
          y="-1.6"
          width="24.2"
          height="24.2"
          rx="1.4"
          fill="none"
          stroke={color}
          strokeWidth="0.75"
        />
      )}
      {frame === "scan_me" && (
        <text
          x="10.5"
          y="26.4"
          textAnchor="middle"
          fontFamily="system-ui, sans-serif"
          fontSize="3.1"
          fontWeight="700"
          letterSpacing="0.3"
          fill={color}
        >
          SCAN ME
        </text>
      )}
    </svg>
  );
}
