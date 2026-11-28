import { memo } from 'react';
import {
  BaseEdge,
  EdgeLabelRenderer,
  getBezierPath,
  getSmoothStepPath,
  type EdgeProps,
} from '@xyflow/react';
import type { Point, RelationshipEdge as RelationshipEdgeType } from './layout';

/** An orthogonal polyline with rounded corners, plus the midpoint of its longest segment. */
function routedPath(points: Point[], radius = 10): [string, number, number] {
  let path = `M ${points[0].x} ${points[0].y}`;
  for (let index = 1; index < points.length - 1; index += 1) {
    const previous = points[index - 1];
    const corner = points[index];
    const next = points[index + 1];
    const inLength = Math.hypot(corner.x - previous.x, corner.y - previous.y);
    const outLength = Math.hypot(next.x - corner.x, next.y - corner.y);
    const r = Math.min(radius, inLength / 2, outLength / 2);
    const before = {
      x: corner.x - ((corner.x - previous.x) / (inLength || 1)) * r,
      y: corner.y - ((corner.y - previous.y) / (inLength || 1)) * r,
    };
    const after = {
      x: corner.x + ((next.x - corner.x) / (outLength || 1)) * r,
      y: corner.y + ((next.y - corner.y) / (outLength || 1)) * r,
    };
    path += ` L ${before.x} ${before.y} Q ${corner.x} ${corner.y} ${after.x} ${after.y}`;
  }
  const last = points[points.length - 1];
  path += ` L ${last.x} ${last.y}`;
  let label = { x: (points[0].x + last.x) / 2, y: (points[0].y + last.y) / 2 };
  let longest = -1;
  for (let index = 1; index < points.length; index += 1) {
    const length = Math.hypot(points[index].x - points[index - 1].x, points[index].y - points[index - 1].y);
    if (length > longest) {
      longest = length;
      label = {
        x: (points[index].x + points[index - 1].x) / 2,
        y: (points[index].y + points[index - 1].y) / 2,
      };
    }
  }
  return [path, label.x, label.y];
}

/** Crow's-foot notation: a bar for "one", a fork for "many", a circle for "optional". */
function CardinalityMark({
  direction,
  many,
  optional,
  x,
  y,
}: {
  direction: 1 | -1;
  many: boolean;
  optional: boolean;
  x: number;
  y: number;
}) {
  const near = x + direction * 3;
  const middle = x + direction * 10;
  const far = x + direction * 17;
  return (
    <g className="cardinality-mark" aria-hidden="true">
      {many ? (
        <>
          <path d={`M ${middle} ${y} L ${near} ${y - 5}`} />
          <path d={`M ${middle} ${y} L ${near} ${y + 5}`} />
        </>
      ) : (
        <path d={`M ${near + direction * 2} ${y - 5} L ${near + direction * 2} ${y + 5}`} />
      )}
      {optional ? (
        <circle cx={far} cy={y} r={3.2} />
      ) : (
        <path d={`M ${far} ${y - 5} L ${far} ${y + 5}`} />
      )}
    </g>
  );
}

export const RelationshipEdge = memo(function RelationshipEdge({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  data,
}: EdgeProps<RelationshipEdgeType>) {
  const route = data?.route;
  const [path, labelX, labelY] =
    route && route.length >= 2
      ? routedPath(route)
      : data?.crossSchema
        ? getBezierPath({ sourceX, sourceY, sourcePosition, targetX, targetY, targetPosition, curvature: 0.35 })
        : getSmoothStepPath({
          sourceX,
          sourceY,
          sourcePosition,
          targetX,
          targetY,
          targetPosition,
          borderRadius: 12,
          offset: 22,
        });
  if (!data) return null;
  const { relationship, color, highlighted, hovered, dimmed } = data;
  const className = [
    'relationship',
    data.crossSchema ? 'is-cross-schema' : '',
    highlighted ? 'is-highlighted' : '',
    dimmed ? 'is-dimmed' : '',
  ]
    .join(' ')
    .trim();

  return (
    <g className={className} style={{ '--edge': color } as React.CSSProperties}>
      <BaseEdge id={id} path={path} interactionWidth={18} className="relationship__path" />
      <CardinalityMark
        direction={1}
        many={false}
        optional={relationship.source_optional}
        x={sourceX}
        y={sourceY}
      />
      <CardinalityMark
        direction={-1}
        many={!relationship.source_unique}
        optional
        x={targetX}
        y={targetY}
      />
      {hovered && (
        <EdgeLabelRenderer>
          <div
            className="relationship-label"
            style={{ transform: `translate(-50%, -50%) translate(${labelX}px, ${labelY}px)` }}
          >
            <span>
              {relationship.source_table}.{relationship.source_columns.join(', ')}
            </span>
            <b>→</b>
            <span>
              {relationship.target_table}.{relationship.target_columns.join(', ')}
            </span>
          </div>
        </EdgeLabelRenderer>
      )}
    </g>
  );
});
