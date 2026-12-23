import { cn } from "@/lib/utils"

function Skeleton({
  className,
  animated,
  ...props
}: React.ComponentProps<"div"> & { animated?: boolean }) {
  return (
    <div
      data-slot="skeleton"
      data-animated={animated === false ? "false" : undefined}
      className={cn("animate-pulse rounded-md bg-muted", className)}
      {...props}
    />
  )
}

export { Skeleton }
