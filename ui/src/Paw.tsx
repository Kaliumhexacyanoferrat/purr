/** PURR's mark: a cat paw (four toe beans and a big pad). Inherits the text colour. */
export default function Paw(props: { size?: number; class?: string }) {
  return (
    <svg
      class={props.class}
      width={props.size ?? 18}
      height={props.size ?? 18}
      viewBox="0 0 64 64"
      fill="currentColor"
      aria-hidden="true"
    >
      <ellipse cx="15.5" cy="29" rx="6" ry="7.5" transform="rotate(-22 15.5 29)" />
      <ellipse cx="25.5" cy="17.5" rx="6" ry="8" transform="rotate(-8 25.5 17.5)" />
      <ellipse cx="38.5" cy="17.5" rx="6" ry="8" transform="rotate(8 38.5 17.5)" />
      <ellipse cx="48.5" cy="29" rx="6" ry="7.5" transform="rotate(22 48.5 29)" />
      <path d="M32 31.5c-9.5 0-17.5 8.4-17.5 15.6 0 5.6 4.4 8.9 10 8.1 3.4-.5 4.9-2.4 7.5-2.4s4.1 1.9 7.5 2.4c5.6.8 10-2.5 10-8.1 0-7.2-8-15.6-17.5-15.6z" />
    </svg>
  );
}
