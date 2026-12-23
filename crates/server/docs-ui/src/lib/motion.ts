import { createContext, createElement, use, useState, type ReactNode } from "react"
import { MotionConfig, type Transition, type Variants } from "motion/react"

const AnimationsContext = createContext(true)

export function Animations({
  enabled,
  children,
}: {
  enabled?: boolean
  children?: ReactNode
}) {
  const parent = useAnimated()
  const on = enabled ?? parent
  return createElement(
    AnimationsContext,
    { value: on },
    createElement(
      MotionConfig,
      { skipAnimations: !on },
      createElement(
        "span",
        {
          style: { display: "contents" },
          "data-animated": on ? undefined : "false",
        },
        children
      )
    )
  )
}

export const useAnimated = () => use(AnimationsContext)

export const useAnimatedAttr = (): { "data-animated"?: "false" } =>
  useAnimated() ? {} : { "data-animated": "false" }

export function withAnimated<P extends object>(
  Component: (props: P) => ReactNode,
  name = Component.name.replace(/Base$/, "")
) {
  function Animated({ animated, ...props }: P & { animated?: boolean }) {
    const content = createElement(Component, props as unknown as P)
    return animated === undefined
      ? content
      : createElement(Animations, { enabled: animated }, content)
  }
  Animated.displayName = name
  return Animated
}

export function useGestures<T extends object>(gestures: T): Partial<T> {
  return useAnimated() ? gestures : {}
}

export const spring: Transition = {
  type: "spring",
  stiffness: 380,
  damping: 38,
}

export const softSpring: Transition = {
  type: "spring",
  stiffness: 260,
  damping: 32,
}

export const fast: Transition = {
  default: { type: "spring", stiffness: 520, damping: 33 },
  opacity: { duration: 0.15, ease: "easeOut" },
}

export const popup: Variants = {
  hidden: { opacity: 0, scale: 0.94, y: -2 },
  visible: { opacity: 1, scale: 1, y: 0 },
}

export const press = { whileTap: { scale: 0.97 } }
export const usePress = () => useGestures(press)

export function popFrom(
  side: "top" | "bottom" | "left" | "right" | "inline-start" | "inline-end"
): Variants {
  const from = {
    top: { y: 4 },
    bottom: { y: -4 },
    left: { x: 4 },
    "inline-start": { x: 4 },
    right: { x: -4 },
    "inline-end": { x: -4 },
  }[side]

  return {
    hidden: { opacity: 0, scale: 0.94, ...from },
    visible: { opacity: 1, scale: 1, x: 0, y: 0 },
  }
}

export function useOpenState<D>({
  open,
  defaultOpen = false,
  onOpenChange,
}: {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?: (open: boolean, details: D) => void
}) {
  const [inner, setInner] = useState(defaultOpen)

  return [
    open ?? inner,
    (next: boolean, details: D) => {
      setInner(next)
      onOpenChange?.(next, details)
    },
  ] as const
}
