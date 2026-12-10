// Sample recipes for this device, to see the app with content in it. They are real recipes in
// every way, told apart only by an id that starts with "demo-", so they can be removed together.
// The matching sample recipes for the community live on the server (see SEED_DEMO in DEPLOY.md).

import { addRecipeToList, deleteRecipe, getData, saveRecipe } from './store'
import type { Ingredient, Recipe } from './types'

/** Shown in Settings only while developing, or when the app is built with VITE_DEMO=1. */
export const demoEnabled = import.meta.env.DEV || import.meta.env.VITE_DEMO === '1'

const PREFIX = 'demo-'

type Sample = {
  name: string
  steps: string
  /** emoji, name, quantity, unit */
  ingredients: [string, string, number, string][]
  /** Goes to the shopping list, so it shows under "De la semana". */
  week?: boolean
  fromCommunity?: boolean
}

const SAMPLES: Sample[] = [
  {
    name: 'Sopa de verduras (ejemplo)',
    week: true,
    steps: 'Pica todas las verduras en cubos.\nSofríe la cebolla con un poco de aceite.\nAgrega la zanahoria y la papa, cubre con agua y cocina 25 minutos.\nAl final agrega la espinaca y la sal.',
    ingredients: [
      ['🥕', 'Zanahoria', 3, 'pza'],
      ['🥔', 'Papa', 2, 'pza'],
      ['🧅', 'Cebolla', 1, 'pza'],
      ['🥬', 'Espinaca', 1, 'manojo'],
      ['🧂', 'Sal', 1, 'cdta'],
    ],
  },
  {
    name: 'Tacos de pollo (ejemplo)',
    week: true,
    steps: 'Cuece el pollo con sal y deshébralo.\nCalienta las tortillas en un comal.\nSirve el pollo con cebolla y cilantro picados.\nAcompaña con aguacate y limón al gusto.',
    ingredients: [
      ['🍗', 'Pollo', 500, 'g'],
      ['🫓', 'Tortillas', 12, 'pza'],
      ['🧅', 'Cebolla', 1, 'pza'],
      ['🌿', 'Cilantro', 1, 'manojo'],
      ['🍋', 'Limón', 3, 'pza'],
      ['🥑', 'Aguacate', 2, 'pza'],
    ],
  },
  {
    name: 'Guacamole (ejemplo)',
    steps: 'Machaca los aguacates con un tenedor.\nPica el jitomate, la cebolla, el cilantro y el chile muy finos.\nMezcla todo con el jugo de limón y sal.',
    ingredients: [
      ['🥑', 'Aguacate', 3, 'pza'],
      ['🍅', 'Jitomate', 1, 'pza'],
      ['🧅', 'Cebolla', 0.5, 'pza'],
      ['🌿', 'Cilantro', 1, 'manojo'],
      ['🍋', 'Limón', 2, 'pza'],
      ['🌶️', 'Chile', 1, 'pza'],
    ],
  },
  {
    name: 'Hot cakes (ejemplo)',
    steps: 'Mezcla los huevos, la leche y la mantequilla derretida.\nAgrega harina hasta tener una masa suave.\nCuece cada hot cake en un sartén caliente, 2 minutos por lado.',
    ingredients: [
      ['🥚', 'Huevo', 2, 'pza'],
      ['🥛', 'Leche', 1, 'taza'],
      ['🧈', 'Mantequilla', 2, 'cda'],
      ['🍌', 'Plátano', 2, 'pza'],
    ],
  },
  {
    name: 'Pasta con champiñones (ejemplo)',
    fromCommunity: true,
    steps: 'Cuece la pasta en agua con sal.\nSofríe el ajo y los champiñones en mantequilla.\nMezcla con la pasta y cubre con queso rallado.',
    ingredients: [
      ['🍝', 'Pasta', 250, 'g'],
      ['🍄', 'Champiñones', 200, 'g'],
      ['🧄', 'Ajo', 2, 'pza'],
      ['🧀', 'Queso', 100, 'g'],
    ],
  },
  {
    name: 'Ensalada fresca (ejemplo)',
    steps: '',
    ingredients: [
      ['🥬', 'Lechuga', 1, 'pza'],
      ['🥒', 'Pepino', 1, 'pza'],
      ['🍅', 'Jitomate', 2, 'pza'],
    ],
  },
]

const isDemo = (r: Recipe) => r.id.startsWith(PREFIX)

export const countDemoRecipes = (recipes: Recipe[]) => recipes.filter(isDemo).length

/** Adds the samples that are not there yet. Returns how many were added. */
export function loadDemoRecipes(): number {
  const have = new Set(getData().recipes.map((r) => r.id))
  let added = 0
  SAMPLES.forEach((s, n) => {
    const id = `${PREFIX}${n + 1}`
    if (have.has(id)) return
    const ingredients: Ingredient[] = s.ingredients.map(([emoji, name, qty, unit]) => ({
      kind: 'generic',
      name,
      emoji,
      qty,
      unit,
    }))
    saveRecipe({
      id,
      name: s.name,
      photo: null,
      ingredients,
      steps: s.steps || undefined,
      // Newest first in the list, a few hours apart.
      createdAt: Date.now() - n * 3 * 60 * 60 * 1000,
      fromCommunity: s.fromCommunity,
    })
    if (s.week) addRecipeToList(id, ingredients)
    added++
  })
  return added
}

/** Removes the samples, and what they put on the shopping list. */
export function removeDemoRecipes(): number {
  const demo = getData().recipes.filter(isDemo)
  demo.forEach((r) => deleteRecipe(r.id))
  return demo.length
}
